//! Port of `LadderTests.cs`. The incremental ladder (solver/docs/030) keeps one
//! state table while the window grows from one start. It must find what a
//! fresh search of each window finds, in both variants: with the pruned
//! children left out, and with them stored. Plus `GrowPolicy`
//! (`improve --grow-per-start`).

use std::sync::{Arc, Mutex};

use ff_physics::{Room, SolutionValidator};
use ff_search::level_reduction::LevelReduction;
use ff_search::window_optimizer::{WindowOptimizer, WindowOptions, WindowReport};
use ff_testkit::{Trial, case, corpus, run};
use ffsolve::format::n0;
use ffsolve::grow_policy::GrowPolicy;

const CLASS: &str = "LadderTests";

/// C# `TestCorpus.Solution(name)`: the archive's original solution.
fn solution(name: &str) -> String {
    corpus().try_read_original_solution(name).unwrap_or_else(|| panic!("no reference solution for {name}"))
}

/// For every start and rung: the same outcome, the same bound, and a shortcut
/// of the same length. Each ladder shortcut splices into a solution that still
/// solves the level. In all, the ladder expands no more nodes than the fresh
/// windows. Run on the solutions the game shipped with, which still hold
/// shortcuts (hole: 2-4 moves around moves 113-232).
fn the_ladder_finds_what_fresh_windows_find(
    name: &str,
    from: i32,
    to: i32,
    every: i32,
    window: i32,
    max_window: i32,
    store_pruned: bool,
) {
    let level = Arc::new(corpus().load_level(name).unwrap());
    let moves = solution(name);
    let len = moves.len() as i32;
    let starts: Vec<i32> = (from..=to.min(len - window)).step_by(every as usize).collect();

    let reduction = LevelReduction::verified(&level, Some(&moves)).unwrap();
    let results = WindowOptimizer::new(Arc::clone(&level), Some(reduction))
        .ladder(
            &moves,
            &starts,
            window,
            4,
            max_window,
            &WindowOptions { node_limit: i64::MAX, threads: 4, ..WindowOptions::default() },
            None,
            store_pruned,
        )
        .unwrap();

    let (mut fresh, mut ladder) = (0i64, 0i64);
    let mut shortcuts = 0;
    for r in &results {
        assert_eq!(r.fresh.len(), r.incremental.len(), "{name} start {}: the rung counts differ", r.start);
        for (f, c) in r.fresh.iter().zip(&r.incremental) {
            let at = format!("{name} start {}, window {} (store pruned {store_pruned})", r.start, f.window);
            assert_eq!(f.window, c.window, "{at}");
            assert_eq!(f.outcome, c.outcome, "{at}");
            assert_eq!(f.bound, c.bound, "{at}");
            assert_eq!(f.shortcut.as_ref().map(String::len), c.shortcut.as_ref().map(String::len), "{at}");
            fresh += f.expanded;
            ladder += c.expanded;
            if let Some(shortcut) = &c.shortcut {
                shortcuts += 1;
                let start = r.start as usize;
                let spliced = format!("{}{shortcut}{}", &moves[..start], &moves[start + c.window as usize..]);
                let mut room = Room::new(Arc::clone(&level)).unwrap();
                assert!(
                    SolutionValidator::validate(&mut room, &spliced).solved,
                    "{at}: the shortcut does not splice in"
                );
            }
        }
    }

    assert!(ladder <= fresh, "{name}: the ladder expanded {} nodes, the fresh windows {}", n0(ladder), n0(fresh));
    if name == "hole" {
        assert!(shortcuts > 0, "hole's shipped solution has shortcuts in this stretch; none was found");
    }
}

fn a_per_start_block_skips_that_start_only_and_is_counted_per_size() {
    let policy = GrowPolicy::new();
    assert_eq!(GrowPolicy::start_of("AA|BB|16"), "AA");
    assert!(!policy.skips("AA|BB|16"));

    policy.limited("AA|BB|16");
    assert!(policy.skips("AA|CC|20"), "a bigger window from the blocked start");
    assert!(policy.skips("AA|DD|20"), "any window from that room, wherever a splice moved it");
    assert!(!policy.skips("BB|CC|20"), "another start goes on");
    assert_eq!(policy.blocked(), 1);
    assert_eq!(policy.blocked_at_size(), 2);

    policy.next_size();
    assert_eq!(policy.blocked_at_size(), 0);
    assert!(policy.skips("AA|EE|24"));
    assert_eq!(policy.blocked_at_size(), 1);
}

/// `GrowPolicy::window_count` must count the windows a round really lists, or
/// the per-start run stops early or never.
fn the_window_count_matches_the_first_pass(name: &str, window: i32, stride: i32) {
    let level = Arc::new(corpus().load_level(name).unwrap());
    let moves = corpus().try_read_solution(name).unwrap_or_else(|| solution(name));
    let reports: Arc<Mutex<Vec<WindowReport>>> = Arc::default();
    let sink = Arc::clone(&reports);
    let reduction = LevelReduction::verified(&level, Some(&moves)).unwrap();
    WindowOptimizer::new(Arc::clone(&level), Some(reduction))
        .optimize(
            &moves,
            &WindowOptions {
                window,
                stride,
                node_limit: 1,
                threads: 4,
                window_done: Some(Arc::new(move |r: &WindowReport| sink.lock().unwrap().push(r.clone()))),
                ..WindowOptions::default()
            },
        )
        .unwrap();
    let first_pass = reports.lock().unwrap().iter().filter(|r| r.pass == 1).count() as i32;
    assert_eq!(GrowPolicy::window_count(moves.len() as i32, window, stride), first_pass);
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();

    let ladders: [(&str, i32, i32, i32, i32, i32, bool); 7] = [
        ("hole", 100, 240, 8, 12, 28, false),
        ("hole", 100, 240, 8, 12, 28, true),
        ("cannons", 0, 200, 10, 8, 20, false),
        ("cannons", 0, 200, 10, 8, 20, true),
        ("start", 0, 120, 8, 8, 24, false),
        ("start", 0, 120, 8, 8, 24, true),
        ("briefcase", 0, 400, 20, 8, 20, true),
    ];
    for (name, from, to, every, window, max_window, store_pruned) in ladders {
        trials.push(case(
            format!(
                "{CLASS}::TheLadder_FindsWhatFreshWindowsFind::{name},{from},{to},{every},{window},{max_window},{store_pruned}"
            ),
            move || the_ladder_finds_what_fresh_windows_find(name, from, to, every, window, max_window, store_pruned),
        ));
    }

    trials.push(case(
        format!("{CLASS}::APerStartBlock_SkipsThatStartOnly_AndIsCountedPerSize"),
        a_per_start_block_skips_that_start_only_and_is_counted_per_size,
    ));

    for (name, window, stride) in [("hole", 16, 4), ("hole", 30, 4), ("cannons", 12, 3)] {
        trials
            .push(case(format!("{CLASS}::TheWindowCount_MatchesTheFirstPass::{name},{window},{stride}"), move || {
                the_window_count_matches_the_first_pass(name, window, stride)
            }));
    }

    run(trials);
}
