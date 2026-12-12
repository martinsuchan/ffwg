//! Golden test of the compact state key and the store's hash (wave 2a):
//! - `matches::<level>`: for the states in `tests-data/golden/codec.csv` (12
//!   per level, given as wide keys from seeded random walks), the plain and the
//!   canonical compact key (`StateKeyCodec`) and `StateStore::hash` of the
//!   plain key, plus the decode back to the wide key;
//! - `store_hash_vectors`: `StateStore::hash([0, 1, .., n-1])` for n = 0..=20,
//!   `tests-data/golden/codec-hashes.in`.
//!
//! Both files were written by a scratch C# console against `FishFillets.Search`
//! and matched byte for byte at the `rust-parity` tag; since solver/docs/047
//! (position tables) the compact keys in `codec.csv` are Rust's own, and the
//! C# file lives on as `codec-legacy.csv`, which `StateKeyCodec::legacy` (the
//! window optimiser's key) must reproduce. `UPDATE_BASELINE=1`
//! recomputes the keys and hashes from Rust (keeping the wide keys; a level not
//! yet in the file gets 12 states from a XorShift walk):
//! `cargo test --release -p ff-search --test codec_golden`.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use ff_physics::Room;
use ff_search::state_key_codec::StateKeyCodec;
use ff_search::state_store::StateStore;
use ff_testkit::golden::{BlockFile, check_file};
use ff_testkit::{Trial, XorShift, case, fnv1a_utf16, run};

const HEADER: &str = "level;wide;compact;canonical;hash\n";

fn main() {
    let names: Vec<String> = ff_testkit::corpus().level_names().unwrap().to_vec();
    let mut trials: Vec<Trial> = Vec::new();
    // codec.csv: Rust's key (solver/docs/047); codec-legacy.csv: the docs/027
    // layout C# wrote, which StateKeyCodec::legacy must still match.
    for (file, legacy, prefix) in [("codec.csv", false, "matches"), ("codec-legacy.csv", true, "legacy")] {
        let golden = Arc::new(
            BlockFile::load(file, names.clone(), |line| {
                if line.starts_with("level;") { None } else { line.split(';').next().map(str::to_string) }
            })
            .with_preamble(HEADER),
        );

        let g = Arc::clone(&golden);
        trials.push(case(format!("CodecGolden::{prefix}_covers_every_level"), move || g.check_keys()));
        for name in names.clone() {
            let golden = Arc::clone(&golden);
            trials.push(case(format!("CodecGolden::{prefix}::{name}"), move || {
                let block = golden.get(&name);
                let states = match block.as_deref() {
                    Some(block) => block.lines().map(|row| hex(row.split(';').nth(1).expect("wide column"))).collect(),
                    None => walk_states(&name),
                };
                golden.check(&name, &rows(&name, &states, legacy));
            }));
        }
    }

    trials.push(case("CodecGolden::store_hash_vectors", || {
        let hashes: Vec<String> =
            (0..=20u8).map(|n| StateStore::hash(&(0..n).collect::<Vec<u8>>()).to_string()).collect();
        check_file("codec-hashes.in", &format!("[{}]\n", hashes.join(", ")));
    }));

    run(trials);
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex")).collect()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(s, "{b:02X}").unwrap();
        s
    })
}

/// The level's block: one row per wide key (over all mutable models).
fn rows(name: &str, states: &[Vec<u8>], legacy: bool) -> String {
    let level = ff_testkit::corpus().load_level(name).unwrap();
    let mut codec = if legacy {
        StateKeyCodec::legacy(&level, &level.mutable_models)
    } else {
        StateKeyCodec::new(&level, &level.mutable_models)
    };
    let mut out = String::new();
    for wide in states {
        assert_eq!(wide.len(), codec.wide_size(), "{name}: wide key size");
        let mut plain = vec![0u8; codec.compact_size()];
        codec.set_canonical(false);
        codec.encode(wide, &mut plain);
        let mut back = vec![0u8; codec.wide_size()];
        codec.decode(&plain, &mut back);
        assert_eq!(*wide, back, "{name}: decode of {}", to_hex(wide));

        let mut canonical = vec![0u8; codec.compact_size()];
        codec.set_canonical(true);
        codec.encode(wide, &mut canonical);
        writeln!(out, "{name};{};{};{};{}", to_hex(wide), to_hex(&plain), to_hex(&canonical), StateStore::hash(&plain))
            .unwrap();
    }

    out
}

/// 12 distinct states of a seeded random walk (for a level new to the file).
fn walk_states(name: &str) -> Vec<Vec<u8>> {
    let level = Arc::new(ff_testkit::corpus().load_level(name).unwrap());
    let mobile = level.mutable_models.to_vec();
    let mut room = Room::new(Arc::clone(&level)).unwrap();
    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let count = room.get_move_symbols(&mut symbols) as i32;
    let mut rng = XorShift::new(fnv1a_utf16(name));
    let mut wide = vec![0u8; mobile.len() * 5];
    let mut seen = HashSet::new();
    let mut states = Vec::new();
    for step in 0..4000 {
        if states.len() == 12 {
            break;
        }

        if step % 300 == 0 || step % 37 == 0 {
            room.write_state_key_for(&mut wide, &mobile);
            if seen.insert(wide.clone()) {
                states.push(wide.clone());
            }
        }

        room.apply_move(symbols[rng.next(0, count) as usize]);
        if !room.is_solvable() || room.is_solved() {
            room.reset();
        }
    }

    states
}
