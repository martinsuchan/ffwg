//! Port of `Micro/ScenarioTests.cs`: the scenario set (`solver/scenarios/*.lvl`):
//! one small level per classic item situation, each with a one-line lesson and
//! the traps it guards against (solver/docs/039). Every claim a file makes is
//! judged against the independent oracle, never against a solver under test;
//! then the default A* has to match the optimum.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::n0;
use common::reference_bfs::{self, INFINITE, StateGraph};
use ff_physics::{Corpus, Room, SolutionValidator};
use ff_search::solver::{SolveOptions, Solver};
use ff_testkit::micro::{scenario_level, scenario_levels};
use ff_testkit::{TrapOutcome, Trial, case, run};

const CLASS: &str = "ScenarioTests";

type Method = (&'static str, fn(&str));

fn main() {
    let mut trials: Vec<Trial> = vec![
        case(format!("{CLASS}::Corpus_IsThereAndSharesNoNameWithTheMicroLevels"), corpus_is_there),
        case(format!("{CLASS}::Corpus_FindsTheSameScenarios"), corpus_finds_the_same),
    ];

    let methods: [Method; 4] = [
        ("Scenario_HasTenToTwentyMovesALessonAndATrap", has_moves_lesson_and_trap),
        ("Oracle_ConfirmsExpectedOptimum", oracle),
        ("Traps_FailTheWayTheySay", traps),
        ("Solver_FindsTheOptimum", solver_finds_the_optimum),
    ];
    for (method, body) in methods {
        for level in scenario_levels() {
            let name = level.name.clone();
            trials.push(case(format!("{CLASS}::{method}::{name}"), move || body(&name)));
        }
    }

    run(trials);
}

fn corpus_is_there() {
    let count = scenario_levels().len();
    assert!(count >= 12, "the scenario set went missing ({count} levels)");

    // ReferenceBfs caches graphs by level name, so the two sets must not collide.
    let micro = ff_testkit::micro_level_names();
    let clash: Vec<&str> =
        scenario_levels().iter().map(|l| l.name.as_str()).filter(|n| micro.iter().any(|m| m == n)).collect();
    assert!(clash.is_empty(), "scenario names also used in Micro/Levels: {}", clash.join(", "));
}

/// `ffgame` finds scenarios through `Corpus`; it must see the same set.
fn corpus_finds_the_same() {
    let corpus = Corpus::resolve(None, None).unwrap();
    let ours: Vec<String> = scenario_levels().iter().map(|l| l.name.clone()).collect();
    assert_eq!(ours, corpus.scenario_names());
}

/// The set's own contract: 10-20 moves, a lesson, at least one trap.
fn has_moves_lesson_and_trap(name: &str) {
    let micro = scenario_level(name);
    let expect = micro.expect.unwrap_or_else(|| panic!("{name}: a scenario must be solvable"));
    assert!((10..=20).contains(&expect), "{name}: expect {expect} is outside 10-20");
    assert!(micro.lesson.as_ref().is_some_and(|l| !l.trim().is_empty()), "{name}: missing '# lesson:'");
    assert!(!micro.traps.is_empty(), "{name}: missing '# trap:'");
}

fn oracle(name: &str) {
    let micro = scenario_level(name);
    let graph = reference_bfs::for_level(micro);

    assert_eq!(
        micro.expect,
        graph.optimum(),
        "{name}: the file says {:?}, the oracle finds {} over {} states (one optimum: {})",
        micro.expect,
        graph.optimum().map_or_else(|| "none".to_string(), |o| o.to_string()),
        n0(graph.count() as i64),
        graph.optimal_moves().unwrap_or_else(|| "-".to_string())
    );

    let moves = graph.optimal_moves().unwrap();
    let mut room = Room::new(Arc::new(micro.build())).unwrap();
    assert!(SolutionValidator::validate(&mut room, &moves).solved, "{name}: oracle path does not replay");
}

/// Each trap is a line of legal moves whose prefix can still be solved and
/// whose last move is the mistake. The walk follows the oracle's own edges.
fn traps(name: &str) {
    let micro = scenario_level(name);
    let graph = reference_bfs::for_level(micro);

    for (moves, outcome) in &micro.traps {
        let label = format!("{name}: trap '{moves}' -> {outcome:?}");
        let symbols: Vec<char> = moves.chars().collect();
        let mut state = 0;
        for (i, &symbol) in symbols[..symbols.len() - 1].iter().enumerate() {
            state = follow(&graph, state, symbol)
                .unwrap_or_else(|| panic!("{label}: move {} ('{symbol}') is refused by the engine", i + 1));
        }

        assert_ne!(INFINITE, graph.distance_to_goal[state], "{label}: already lost before its last move");
        assert!(!graph.solved[state], "{label}: already solved before its last move");

        let end = follow(&graph, state, *symbols.last().unwrap());
        match outcome {
            TrapOutcome::Blocked => assert!(end.is_none(), "{label}: the last move is accepted"),
            TrapOutcome::Dead => {
                let end = end.unwrap_or_else(|| panic!("{label}: the last move is refused"));
                assert!(!graph.solvable[end], "{label}: no fish dies");
            }
            TrapOutcome::Lost => {
                let end = end.unwrap_or_else(|| panic!("{label}: the last move is refused"));
                assert!(graph.solvable[end], "{label}: a fish dies - that is 'dead', not 'lost'");
                assert_eq!(INFINITE, graph.distance_to_goal[end], "{label}: still solvable afterwards");
            }
        }
    }
}

/// The production A* (default options) finds a solution of exactly the oracle's length.
fn solver_finds_the_optimum(name: &str) {
    let micro = scenario_level(name);
    let level = Arc::new(micro.build());
    let result = Solver::new(&level, None).unwrap().solve(&SolveOptions {
        max_nodes: common::NODE_LIMIT,
        time_limit: Some(Duration::from_secs(60)),
        ..SolveOptions::default()
    });

    let moves = result.moves.as_ref().unwrap_or_else(|| panic!("{name}: {}", result.status));
    assert_eq!(micro.expect, Some(moves.encode_utf16().count() as i32), "{name}: A* found {moves}");
    let mut room = Room::new(Arc::clone(&level)).unwrap();
    assert!(SolutionValidator::validate(&mut room, moves).solved, "{name}: A* path does not replay");
}

fn follow(graph: &StateGraph, state: usize, symbol: char) -> Option<usize> {
    graph.edges[state].iter().find(|&&(s, _)| s == symbol).map(|&(_, t)| t)
}
