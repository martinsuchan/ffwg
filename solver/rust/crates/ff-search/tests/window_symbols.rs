//! Port of `WindowSymbolsTests.cs`: `WindowOptions::symbols`, windows only where
//! just the given fish move, searched with only their moves. On windoze (one
//! couple at a time, by the level script) `udlrUDLR` must leave the extra
//! couple's part and every window across a hand-over alone.

use std::sync::{Arc, Mutex};

use ff_physics::{Room, SolutionValidator};
use ff_search::window_optimizer::{WindowOptimizer, WindowOptions, WindowReport};
use ff_testkit::{case, run};

const CLASS: &str = "WindowSymbolsTests";

fn main() {
    run(vec![case(format!("{CLASS}::Windoze_NormalFishOnly_NeverTouchesTheBonusPart"), normal_fish_only)]);
}

fn normal_fish_only() {
    let level = Arc::new(ff_testkit::corpus().load_level("windoze").unwrap());
    let original = ff_testkit::corpus().try_read_solution("windoze").expect("windoze solution");
    const NORMAL: &str = "udlrUDLR";

    let windows: Arc<Mutex<Vec<WindowReport>>> = Arc::default();
    let sink = windows.clone();
    let result = WindowOptimizer::new(level.clone(), None)
        .optimize(
            &original,
            &WindowOptions {
                window: 12,
                stride: 12,
                node_limit: 100_000,
                threads: 2,
                symbols: Some(NORMAL.into()),
                window_done: Some(Arc::new(move |r: &WindowReport| sink.lock().unwrap().push(r.clone()))),
                ..WindowOptions::default()
            },
        )
        .unwrap();

    // Only windows of normal-fish moves were searched (the original's 163-326
    // are the extra couple's, so windows overlapping them are skipped).
    let windows = windows.lock().unwrap();
    assert!(!windows.is_empty());
    for w in windows.iter().filter(|w| w.pass == 1) {
        assert!(w.end <= 163 || w.start >= 327, "window [{}..{}] overlaps the bonus part", w.start, w.end);
    }

    let n = original.len() as i32;
    let all = (n - 12) / 12 + 1 + if (n - 12) % 12 != 0 { 1 } else { 0 };
    assert!((windows.iter().filter(|w| w.pass == 1).count() as i32) < all, "windows with extra-fish moves are skipped");

    // The extra couple's moves are still one block, unchanged, and it solves
    // (C# Regex.Matches(moves, "[wxyzWXYZ]+")).
    let is_extra = |c: char| "wxyzWXYZ".contains(c);
    let mut runs: Vec<String> = Vec::new();
    let mut current = String::new();
    for c in result.moves.chars() {
        if is_extra(c) {
            current.push(c);
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }

    if !current.is_empty() {
        runs.push(current);
    }

    assert_eq!(1, runs.len());
    assert_eq!(&original[163..163 + 164], runs[0]);
    assert!(SolutionValidator::validate(&mut Room::new(level).unwrap(), &result.moves).solved);
}
