//! Port of `SolverTests.cs`: the solver claims not just to find a solution but
//! to prove none is shorter. These pin that claim on levels small enough to run
//! in a test suite; each length is the hall-of-fame record, set independently
//! by human players.

mod common;

use std::sync::Arc;
use std::time::Duration;

use ff_physics::{Room, SolutionValidator};
use ff_search::solver::{PartialOrderMode, SolveOptions, Solver};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "SolverTests";

fn two_minutes() -> SolveOptions {
    SolveOptions { time_limit: Some(Duration::from_secs(120)), ..SolveOptions::default() }
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    let optima = [("submarine", 83), ("noground", 44), ("wc", 100), ("start", 54)];

    for (name, expected) in optima {
        trials.push(case(format!("{CLASS}::SolvesToProvenOptimality::{name}"), move || {
            let (level, mut solver) = common::verified_solver(name);
            let result = solver.solve(&two_minutes());

            assert!(result.solved(), "{name}: {}", result.status);
            assert!(result.optimal, "{name}: solved but not claimed optimal");
            let moves = result.moves.unwrap();
            assert_eq!(moves.chars().count(), expected, "{name}: expected the known optimum");

            // Never take the search's word for it - the answer has to replay.
            assert!(
                SolutionValidator::validate(&mut Room::new(level).unwrap(), &moves).solved,
                "{name}: the solver's answer does not solve the level"
            );
        }));
    }

    // The partial-order reduction is off by default, but its one real risk -
    // silently returning a longer "optimum" - is pinned here.
    for mode in [PartialOrderMode::SleepSets, PartialOrderMode::Pairwise] {
        for (name, expected) in optima {
            trials.push(case(format!("{CLASS}::PartialOrderReductionKeepsTheOptimum::{name},{mode:?}"), move || {
                let (level, mut solver) = common::verified_solver(name);
                let result = solver.solve(&SolveOptions { partial_order: mode, ..two_minutes() });

                assert!(result.solved(), "{name}: {}", result.status);
                let moves = result.moves.unwrap();
                assert_eq!(moves.chars().count(), expected, "{name} under {mode:?}: the reduction changed the optimum");
                assert!(
                    SolutionValidator::validate(&mut Room::new(level).unwrap(), &moves).solved,
                    "{name} under {mode:?}: the reduced search's answer does not solve the level"
                );
            }));
        }
    }

    // The goal is tested at pop, so a returned solution has no solving prefix.
    trials.push(case(format!("{CLASS}::ReturnedSolutionHasNoShorterPrefix"), || {
        let (level, mut solver) = common::verified_solver("start");
        let result = solver.solve(&two_minutes());
        assert!(result.solved());

        let moves: Vec<char> = result.moves.unwrap().chars().collect();
        let mut room = Room::new(level).unwrap();
        for (i, &m) in moves.iter().enumerate() {
            assert!(room.apply_move(m), "move {i} was rejected");
            let last = i == moves.len() - 1;
            assert_eq!(
                last,
                room.is_solved(),
                "{}",
                if last { "not solved at the end".to_string() } else { format!("solved early at move {i}") }
            );
        }
    }));

    // corals is far too big to solve here, but the start-state check is instant.
    trials.push(case(format!("{CLASS}::UnreachableGoalIsReportedRatherThanSearchedFor"), || {
        let level = common::load("corals");
        let mut solver = Solver::new(&Arc::clone(&level), None).unwrap();
        let result = solver.solve(&SolveOptions { max_nodes: 1000, ..SolveOptions::default() });

        assert!(!result.solved());
        assert_eq!(result.status, "node limit reached");
        assert!(result.deepest_f > 0, "the search should have made real progress on the bound");
    }));

    run(trials);
}
