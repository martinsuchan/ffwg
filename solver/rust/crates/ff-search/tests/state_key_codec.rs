//! Wave 2a checks of the compact key (not a C# test file):
//! - `matches_csharp::<level>`: keys dumped by the C# `StateKeyCodec` (plain and
//!   canonical) and `StateStore.Hash` for states on random walks
//!   (`data/codec-csharp.csv`, made by a scratch console against
//!   `FishFillets.Search`) must come out byte-identical here;
//! - `round_trip::<level>`: encode/decode against `Room::write_state_key` on
//!   seeded random walks over every corpus, micro and scenario level, with and
//!   without the canonical merge of identical items;
//! - compact sizes from docs/027 and the invariant panics.

use std::sync::Arc;

use ff_physics::{Level, Room};
use ff_search::item_symmetry::ItemSymmetry;
use ff_search::level_reduction::LevelReduction;
use ff_search::state_key_codec::StateKeyCodec;
use ff_search::state_store::StateStore;
use ff_testkit::{CsvTable, Trial, XorShift, case, fnv1a_utf16, run};

const CLASS: &str = "StateKeyCodec";

fn main() {
    let mut trials: Vec<Trial> = Vec::new();

    let table = Arc::new(
        CsvTable::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/codec-csharp.csv")).expect("codec dump"),
    );
    let mut dumped: Vec<String> = table.rows.iter().map(|r| table.get(r, "level").to_string()).collect();
    dumped.dedup();
    for name in dumped {
        let table = Arc::clone(&table);
        trials.push(case(format!("{CLASS}::matches_csharp::{name}"), move || matches_csharp(&table, &name)));
    }

    for name in ff_testkit::corpus().level_names().unwrap() {
        let name = name.clone();
        trials.push(case(format!("{CLASS}::round_trip::{name}"), move || {
            round_trip(Arc::new(ff_testkit::corpus().load_level(&name).unwrap()), &name);
        }));
    }

    for name in ff_testkit::micro_level_names() {
        trials.push(case(format!("{CLASS}::round_trip::micro-{name}"), move || {
            round_trip(Arc::new(ff_testkit::micro_level(&name).build()), &name);
        }));
    }

    for level in ff_testkit::micro::scenario_levels() {
        let name = level.name.clone();
        trials.push(case(format!("{CLASS}::round_trip::scenario-{name}"), move || {
            round_trip(Arc::new(ff_testkit::micro::scenario_level(&name).build()), &name);
        }));
    }

    trials.push(case(format!("{CLASS}::compact_sizes_docs027"), || {
        // docs/027's sizes are for the solver's key: the reduced mobile set
        // (LevelReduction). Over all mutable models they are C#'s dump sizes.
        for (name, reduced, all) in [("society", 16, 17), ("library", 16, 30), ("gems", 115, 141)] {
            let level = Arc::new(ff_testkit::corpus().load_level(name).unwrap());
            let codec = StateKeyCodec::new(&level, &level.mutable_models);
            assert_eq!(all, codec.compact_size(), "{name}, all mutable models");
            assert_eq!(level.mutable_models.len() * 5, codec.wide_size());
            let reduction = LevelReduction::compute(&level).unwrap();
            let codec = StateKeyCodec::new(&level, &reduction.mobile_models);
            assert_eq!(reduced, codec.compact_size(), "{name}, reduced");
        }
    }));
    trials.push(case(format!("{CLASS}::has_symmetry"), || {
        let corpus = ff_testkit::corpus();
        let gems = corpus.load_level("gems").unwrap();
        assert!(StateKeyCodec::new(&gems, &gems.mutable_models).has_symmetry());
        let society = corpus.load_level("society").unwrap();
        let classes = ItemSymmetry::classes(&society, &society.mutable_models);
        assert_eq!(!classes.is_empty(), StateKeyCodec::new(&society, &society.mutable_models).has_symmetry());
    }));
    trials.push(case(format!("{CLASS}::invariants_panic_with_the_csharp_messages"), invariants));

    run(trials);
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex")).collect()
}

fn matches_csharp(table: &CsvTable, name: &str) {
    let level = ff_testkit::corpus().load_level(name).unwrap();
    let mut codec = StateKeyCodec::new(&level, &level.mutable_models);
    let mut rows = 0;
    for row in table.rows.iter().filter(|r| table.get(r, "level") == name) {
        let wide = hex(table.get(row, "wide"));
        let plain = hex(table.get(row, "compact"));
        let canonical = hex(table.get(row, "canonical"));
        let hash: u32 = table.get(row, "hash").parse().unwrap();
        assert_eq!(codec.compact_size(), plain.len());

        let mut compact = vec![0u8; codec.compact_size()];
        codec.set_canonical(false);
        codec.encode(&wide, &mut compact);
        assert_eq!(plain, compact, "plain key of {}", table.get(row, "wide"));
        assert_eq!(hash, StateStore::hash(&compact), "hash");

        let mut back = vec![0u8; codec.wide_size()];
        codec.decode(&compact, &mut back);
        assert_eq!(wide, back, "decode");

        codec.set_canonical(true);
        codec.encode(&wide, &mut compact);
        assert_eq!(canonical, compact, "canonical key of {}", table.get(row, "wide"));
        rows += 1;
    }

    assert!(rows > 0);
}

/// Encode/decode over a seeded random walk (the walk resets when the level can
/// no longer be solved or is solved, so later states stay varied).
fn round_trip(level: Arc<Level>, name: &str) {
    let mobile: Vec<usize> = level.mutable_models.to_vec();
    let mut plain = StateKeyCodec::new(&level, &mobile);
    let mut canonical = StateKeyCodec::new(&level, &mobile);
    plain.set_canonical(false);
    canonical.set_canonical(true);
    let classes = ItemSymmetry::classes(&level, &mobile);
    let in_class: Vec<bool> = (0..mobile.len()).map(|n| classes.iter().any(|c| c.contains(&n))).collect();

    let mut room = Room::new(Arc::clone(&level)).unwrap();
    let mut other = Room::new(Arc::clone(&level)).unwrap();
    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let count = room.get_move_symbols(&mut symbols) as i32;
    let mut rng = XorShift::new(fnv1a_utf16(name));

    let size = plain.compact_size();
    let mut wide = vec![0u8; plain.wide_size()];
    let mut back = vec![0u8; plain.wide_size()];
    let mut again = vec![0u8; plain.wide_size()];
    let mut compact = vec![0u8; size];
    let mut merged = vec![0u8; size];
    let mut remerged = vec![0u8; size];

    for _ in 0..1500 {
        room.write_state_key_for(&mut wide, &mobile);

        // Plain: an exact round trip.
        plain.encode(&wide, &mut compact);
        plain.decode(&compact, &mut back);
        assert_eq!(wide, back, "plain round trip");

        // Canonical: decode gives the same room with identical items possibly
        // swapped, which encodes to the same key, also after the physics restored it.
        canonical.encode(&wide, &mut merged);
        canonical.decode(&merged, &mut back);
        for n in 0..mobile.len() {
            if !in_class[n] {
                assert_eq!(wide[n * 5..n * 5 + 5], back[n * 5..n * 5 + 5], "slot {n} is in no class");
            }
        }
        for members in &classes {
            let mut a: Vec<&[u8]> = members.iter().map(|&n| &wide[n * 5..n * 5 + 5]).collect();
            let mut b: Vec<&[u8]> = members.iter().map(|&n| &back[n * 5..n * 5 + 5]).collect();
            a.sort();
            b.sort();
            assert_eq!(a, b, "a class holds the same items");
        }
        canonical.encode(&back, &mut remerged);
        assert_eq!(merged, remerged, "canonical keys are stable");
        if classes.is_empty() {
            assert_eq!(compact, merged, "no classes: canonical is plain");
        }

        other.restore_mobile(&back, &mobile);
        other.write_state_key_for(&mut again, &mobile);
        assert_eq!(back, again, "the room restores the decoded key");
        canonical.encode(&again, &mut remerged);
        assert_eq!(merged, remerged);

        // The key is all of it: the slack bytes beyond compact_size never matter.
        let mut longer = vec![0xAAu8; size + 3];
        plain.encode(&wide, &mut longer);
        assert_eq!(compact[..], longer[..size]);
        assert_eq!([0xAA; 3], longer[size..]);

        room.apply_move(symbols[rng.next(0, count) as usize]);
        if !room.is_solvable() || room.is_solved() {
            room.reset();
        }
    }
}

fn panic_message(f: impl FnOnce() + std::panic::UnwindSafe) -> String {
    let err = std::panic::catch_unwind(f).expect_err("should panic");
    err.downcast_ref::<String>().cloned().or_else(|| err.downcast_ref::<&str>().map(|s| s.to_string())).unwrap()
}

fn invariants() {
    let level = ff_testkit::corpus().load_level("society").unwrap();
    let mobile: Vec<usize> = level.mutable_models.to_vec();
    let codec = StateKeyCodec::new(&level, &mobile);
    let room = Room::new(Arc::new(level.clone())).unwrap();
    let mut wide = vec![0u8; codec.wide_size()];
    room.write_state_key_for(&mut wide, &mobile);

    // A plain item with a busy bit.
    let item = (0..mobile.len())
        .find(|&n| !level.models[mobile[n]].is_alive && level.models[mobile[n]].out_dir == ff_physics::Dir::No)
        .unwrap();
    let kind = level.models[mobile[item]].kind.clone();
    let mut bad = wide.clone();
    bad[item * 5 + 4] |= 16;
    let expected_flags = wide[item * 5 + 4];
    let message = panic_message(|| codec.encode(&bad, &mut vec![0u8; codec.compact_size()]));
    assert_eq!(
        format!(
            "society: model {} ({kind}) breaks a compact-key invariant: flags 0x{:02X}, expected 0x{expected_flags:02X}",
            mobile[item],
            expected_flags | 16
        ),
        message
    );

    // Far outside the room.
    let mut bad = wide.clone();
    bad[item * 5..item * 5 + 2].copy_from_slice(&500i16.to_le_bytes());
    let y = i16::from_le_bytes([wide[item * 5 + 2], wide[item * 5 + 3]]);
    let message = panic_message(|| codec.encode(&bad, &mut vec![0u8; codec.compact_size()]));
    assert_eq!(
        format!(
            "society: model {} ({kind}) breaks a compact-key invariant: position (500,{y}) outside the compact range",
            mobile[item]
        ),
        message
    );

    // A fish with the 8th flag bit.
    let fish = (0..mobile.len()).find(|&n| level.models[mobile[n]].is_alive).unwrap();
    let mut bad = wide.clone();
    bad[fish * 5 + 4] |= 0x80;
    let message = panic_message(|| codec.encode(&bad, &mut vec![0u8; codec.compact_size()]));
    assert!(message.ends_with(&format!("flags 0x{:02X} use more than 7 bits", wide[fish * 5 + 4] | 0x80)), "{message}");

    assert_eq!("key buffer too small", panic_message(|| codec.encode(&wide[..5], &mut [0u8; 64])));
    assert_eq!("key buffer too small", panic_message(|| codec.decode(&[0u8; 2], &mut [0u8; 500])));
}
