//! Port of `Micro/ReversalSkipTests.cs`: `SolveOptions::skip_reversals` drops,
//! before simulating it, the opposite of the fast move a state was reached
//! by. It may cut the counts, but the answer's length, the status and the
//! proven bound must not change, on 1 thread and on 6.

mod common;

use std::sync::Arc;

use ff_physics::{Level, Room, SolutionValidator};
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{SolveOptions, Solver};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "ReversalSkipTests";

fn main() {
    let mut ids: Vec<String> = ff_testkit::micro_levels().iter().map(|l| format!("micro:{}", l.name)).collect();
    ids.extend(["start", "wc", "noground", "cannons", "wreck", "submarine"].iter().map(|n| format!("corpus:{n}")));

    let mut trials: Vec<Trial> = Vec::new();
    for id in ids {
        for threads in [1, 6] {
            let id = id.clone();
            trials.push(case(format!("{CLASS}::SkippingReversals_KeepsTheOptimum::{id},{threads}"), move || {
                keeps_the_optimum(&id, threads)
            }));
        }
    }

    trials.push(case(format!("{CLASS}::SkippingReversals_SavesWorkOnAConventionalLevel"), saves_work));
    run(trials);
}

fn options(threads: i32, skip_reversals: bool) -> SolveOptions {
    SolveOptions { max_nodes: 3_000_000, threads, skip_reversals, ..SolveOptions::default() }
}

fn keeps_the_optimum(id: &str, threads: i32) {
    let level: Arc<Level> = match id.strip_prefix("micro:") {
        Some(name) => Arc::new(ff_testkit::micro_level(name).build()),
        None => common::load(id.strip_prefix("corpus:").unwrap()),
    };
    let reduction = LevelReduction::compute(&level).unwrap();

    let plain = Solver::new(&level, Some(reduction.clone())).unwrap().solve(&options(threads, false));
    let skipping = Solver::new(&level, Some(reduction)).unwrap().solve(&options(threads, true));

    assert_eq!(plain.status, skipping.status, "{id}: status");
    assert_eq!(
        plain.moves.as_ref().map(|m| m.encode_utf16().count()),
        skipping.moves.as_ref().map(|m| m.encode_utf16().count()),
        "{id}: answer length"
    );
    assert_eq!(plain.deepest_f, skipping.deepest_f, "{id}: bound");
    if let Some(moves) = &skipping.moves {
        let mut room = Room::new(Arc::clone(&level)).unwrap();
        assert!(SolutionValidator::validate(&mut room, moves).solved, "{id}: the answer does not replay");
    }
}

/// On a real level the skip has to fire, and the pruning has to save expansions.
fn saves_work() {
    let level = common::load("wreck");
    let reduction = LevelReduction::compute(&level).unwrap();
    let plain = Solver::new(&level, Some(reduction.clone())).unwrap().solve(&options(1, false));
    let skipping = Solver::new(&level, Some(reduction)).unwrap().solve(&options(1, true));
    assert!(
        (skipping.generated as f64) < plain.generated as f64 * 0.97,
        "generated {} vs {}",
        common::n0(skipping.generated),
        common::n0(plain.generated)
    );
    assert!(
        skipping.expanded < plain.expanded,
        "expanded {} vs {}",
        common::n0(skipping.expanded),
        common::n0(plain.expanded)
    );
}
