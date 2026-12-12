//! Golden test of `ffsolve-rs info <level>` for every level file in
//! solver/levels (the index's 82 plus the hand-made cut-outs), against
//! `tests-data/golden/info.txt` (initially C# `ffsolve info`, byte-identical
//! apart from line ends at the `rust-parity` tag). The file is also read by
//! ff-physics' `corpus` test (`Levels::info_matches_golden`, without the
//! "settled" lines); this test owns it.
//!
//! `UPDATE_BASELINE=1` rewrites the file from Rust's output:
//! `cargo test --release -p ffsolve --test info_golden`.

use std::sync::Arc;

use ff_physics::Room;
use ff_testkit::golden::BlockFile;
use ff_testkit::{Trial, case, corpus, run};

fn main() {
    let names = level_files();
    let golden = Arc::new(BlockFile::load("info.txt", names.clone(), |line| {
        line.strip_prefix("level      ").map(str::to_string)
    }));

    let mut trials: Vec<Trial> = Vec::new();
    let g = Arc::clone(&golden);
    trials.push(case("InfoGolden::covers_every_level", move || g.check_keys()));
    for name in names {
        let golden = Arc::clone(&golden);
        trials.push(case(format!("InfoGolden::matches::{name}"), move || {
            let level = Arc::new(corpus().load_level(&name).unwrap());
            let room = Room::new(Arc::clone(&level)).unwrap();
            golden.check(&name, &ffsolve::info_text(&level, &room));
        }));
    }

    run(trials);
}

/// Level files in solver/levels (index.json and images.json excluded), ordinal order.
fn level_files() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(corpus().levels_dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .filter(|n| n != "index" && n != "images")
        .collect();
    names.sort();
    names
}
