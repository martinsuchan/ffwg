//! Port of `Micro/ParallelSolverTests.cs`: at weight 1, parallel expansion
//! expands exactly the nodes the serial search does, in the same order, so the
//! answer and every count are identical - which is what lets the serial
//! micro baseline stand for parallel runs too.
//!
//! Modes: `stuck` (the default rule; workers share its per-layout cache),
//! `nostuck`, and `probation` (the rule on a probation of 64 expansions, short
//! enough to end part-way through a parallel batch).

mod common;

use std::sync::Arc;

use ff_physics::Level;
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{SolveOptions, Solver};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "ParallelSolverTests";

fn main() {
    let mut ids: Vec<String> = ff_testkit::micro_levels().iter().map(|l| format!("micro:{}", l.name)).collect();
    ids.extend(["start", "wc", "noground", "cannons"].iter().map(|n| format!("corpus:{n}")));

    let mut trials: Vec<Trial> = Vec::new();
    for id in ids {
        for mode in ["stuck", "nostuck", "probation"] {
            let id = id.clone();
            trials.push(case(format!("{CLASS}::Parallel_IdenticalToSerial::{id},{mode}"), move || {
                let stuck = mode != "nostuck";
                let probation = if mode == "probation" { 64 } else { 0 };
                let level: Arc<Level> = match id.strip_prefix("micro:") {
                    Some(name) => Arc::new(ff_testkit::micro_level(name).build()),
                    None => common::load(id.strip_prefix("corpus:").unwrap()),
                };
                let reduction = LevelReduction::compute(&level).unwrap();
                let options = |threads| SolveOptions {
                    max_nodes: 3_000_000,
                    threads,
                    detect_stuck: stuck,
                    stuck_probation: probation,
                    ..SolveOptions::default()
                };

                let serial = Solver::new(&level, Some(reduction.clone())).unwrap().solve(&options(1));
                let parallel = Solver::new(&level, Some(reduction)).unwrap().solve(&options(6));

                assert_eq!(serial.status, parallel.status, "{id}: status");
                assert_eq!(serial.moves, parallel.moves, "{id}: answer");
                assert_eq!(serial.expanded, parallel.expanded, "{id}: expansions");
                assert_eq!(serial.generated, parallel.generated, "{id}: generated");
                assert_eq!(serial.states_stored, parallel.states_stored, "{id}: stored states");
                assert_eq!(serial.deepest_f, parallel.deepest_f, "{id}: bound");
            }));
        }
    }

    run(trials);
}
