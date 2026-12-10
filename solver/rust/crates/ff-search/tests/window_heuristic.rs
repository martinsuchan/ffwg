//! Port of `WindowHeuristicTests.cs`: the window search's lower bound
//! (`WindowHeuristic`) must never overestimate, or a window would miss a
//! shortcut it should find. Two checks: against the corpus solutions
//! themselves, and against a search with no bound.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ff_physics::{Level, Room};
use ff_search::level_reduction::LevelReduction;
use ff_search::window_optimizer::{WindowHeuristic, WindowOptimizer, WindowOptions, WindowOutcome, WindowReport};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "WindowHeuristicTests";

fn load(name: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(name).unwrap_or_else(|e| panic!("{name}: {e}")))
}

/// C# `TestCorpus.Solution`: the archive's solution (old/ where replaced).
fn solution(name: &str) -> String {
    ff_testkit::corpus().try_read_original_solution(name).unwrap_or_else(|| panic!("no reference solution for {name}"))
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for name in ff_testkit::corpus().levels_with_solutions().unwrap() {
        let n = name.clone();
        trials.push(case(format!("{CLASS}::TheBound_NeverExceedsTheMovesASolutionTakes::{name}"), move || {
            the_bound_never_exceeds(&n)
        }));
    }

    for (name, window) in [("cannons", 10), ("hole", 12), ("start", 12), ("briefcase", 10), ("barrel", 8)] {
        trials.push(case(format!("{CLASS}::EveryBound_FindsWhatABlindSearchFinds::{name},{window}"), move || {
            every_bound_finds_what_a_blind_search_finds(name, window)
        }));
    }

    run(trials);
}

/// A solution's own moves from step k to step j are a path between those two
/// rooms, so no admissible bound may say more than j - k. Checked for every pair
/// up to 40 moves apart, with identical items merged and kept apart.
fn the_bound_never_exceeds(name: &str) {
    const SPAN: usize = 40;
    let level = load(name);
    let moves = solution(name);
    let mut room = Room::new(level.clone()).unwrap();
    let mut states = vec![room.capture()];
    for m in moves.chars() {
        assert!(room.apply_move(m), "{name}: the solution does not replay");
        states.push(room.capture());
    }

    let optimizer = WindowOptimizer::new(level.clone(), Some(LevelReduction::verified(&level, Some(&moves)).unwrap()));
    for merge in [true, false] {
        let mut estimate = optimizer
            .estimator(Some(&WindowOptions { merge_identical_items: merge, ..WindowOptions::default() }))
            .unwrap();
        for j in 1..states.len() {
            for k in j.saturating_sub(SPAN)..j {
                let h = estimate(&states[k], &states[j]);
                assert!(
                    h <= (j - k) as i32,
                    "{name} (merge {merge}): from step {k} to {j} the bound says {h}, the solution takes {}",
                    j - k
                );
            }
        }
    }
}

/// The bounds change how much a window searches, never what it finds: on every
/// window, each one reports the same shortcut length (or none) as a plain
/// breadth-first search, and the walls and items bounds search no more than the
/// plain Manhattan one.
fn every_bound_finds_what_a_blind_search_finds(name: &str, window: i32) {
    let level = load(name);
    let moves = solution(name);
    let reduction = LevelReduction::verified(&level, Some(&moves)).unwrap();

    let run = |heuristic: WindowHeuristic| -> (BTreeMap<i32, (WindowOutcome, i32)>, i64) {
        let reports: Arc<Mutex<Vec<WindowReport>>> = Arc::default();
        let sink = reports.clone();
        let result = WindowOptimizer::new(level.clone(), Some(reduction.clone()))
            .optimize(
                &moves,
                &WindowOptions {
                    window,
                    heuristic,
                    node_limit: i64::MAX,
                    threads: 4,
                    window_done: Some(Arc::new(move |r: &WindowReport| sink.lock().unwrap().push(r.clone()))),
                    ..WindowOptions::default()
                },
            )
            .unwrap();
        let mut by_start = BTreeMap::new();
        for r in reports.lock().unwrap().iter().filter(|r| r.pass == 1) {
            let previous =
                by_start.insert(r.start, (r.outcome, if r.outcome == WindowOutcome::Shortcut { r.bound } else { 0 }));
            assert!(previous.is_none(), "{name}: two pass-1 windows at {}", r.start); // C# ToDictionary throws
        }

        (by_start, result.nodes_explored)
    };

    let (blind, blind_nodes) = run(WindowHeuristic::None);
    let (manhattan, manhattan_nodes) = run(WindowHeuristic::Manhattan);
    let (walls, walls_nodes) = run(WindowHeuristic::Walls);
    let (full, full_nodes) = run(WindowHeuristic::WallsAndItems);

    for (label, got) in [("manhattan", &manhattan), ("walls", &walls), ("walls+items", &full)] {
        assert_eq!(
            blind.keys().collect::<Vec<_>>(),
            got.keys().collect::<Vec<_>>(),
            "{name}: {label} searched other windows"
        );
        for (start, expected) in &blind {
            assert_eq!(expected, &got[start], "{name}: window at {start}, {label} disagrees with the blind search");
        }
    }

    assert!(walls_nodes <= manhattan_nodes, "{name}: the walls bound searched more than Manhattan");
    assert!(full_nodes <= walls_nodes, "{name}: adding the items searched more");
    assert!(manhattan_nodes < blind_nodes);
}
