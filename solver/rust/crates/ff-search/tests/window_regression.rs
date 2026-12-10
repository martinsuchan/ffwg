//! Port of `WindowRegressionTests.cs`: the window optimiser after its rework onto
//! the main solver's machinery (solver/docs/029): parallel rounds, the packed
//! state table, reversal skipping with the window's own rule, identical items
//! merged at the target, a time limit and saving as it goes. Each test pins one
//! of those so that a later change cannot quietly lose it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ff_physics::{Level, Room, RoomSnapshot, SolutionValidator};
use ff_search::level_reduction::LevelReduction;
use ff_search::state_key_codec::StateKeyCodec;
use ff_search::state_store::StateStore;
use ff_search::thread_clock::ThreadClock;
use ff_search::window_optimizer::{
    OptimizeResult, WindowOptimizer, WindowOptions, WindowOrder, WindowOutcome, WindowReport,
};
use ff_testkit::{Completion, Trial, case, ignorable, inconclusive, run};

const CLASS: &str = "WindowRegressionTests";

fn load(name: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(name).unwrap_or_else(|e| panic!("{name}: {e}")))
}

/// C# `TestCorpus.Solution`: the archive's solution (old/ where replaced).
fn solution(name: &str) -> String {
    ff_testkit::corpus().try_read_original_solution(name).unwrap_or_else(|| panic!("no reference solution for {name}"))
}

fn solves(level: &Arc<Level>, moves: &str) -> bool {
    SolutionValidator::validate(&mut Room::new(level.clone()).unwrap(), moves).solved
}

fn optimize(level: &Arc<Level>, moves: &str, options: &WindowOptions) -> OptimizeResult {
    WindowOptimizer::new(level.clone(), None).optimize(moves, options).unwrap()
}

/// Collects `window_done` reports (C# `reports.Add` into a list or `ConcurrentBag`).
fn collector() -> (Arc<Mutex<Vec<WindowReport>>>, ff_search::window_optimizer::WindowDoneFn) {
    let reports: Arc<Mutex<Vec<WindowReport>>> = Arc::default();
    let sink = reports.clone();
    (reports, Arc::new(move |r: &WindowReport| sink.lock().unwrap().push(r.clone())))
}

fn taken(reports: &Arc<Mutex<Vec<WindowReport>>>) -> Vec<WindowReport> {
    reports.lock().unwrap().clone()
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for (name, bundled, expected, max_nodes) in [("linux", 656, 652, 573_234i64), ("hole", 465, 463, 952_606i64)] {
        trials.push(case(
            format!(
                "{CLASS}::CorpusShortcuts_AreFound_TheSameOnAnyThreadCount::{name},{bundled},{expected},{max_nodes}"
            ),
            move || corpus_shortcuts(name, bundled, expected, max_nodes),
        ));
    }

    let singles: Vec<(&str, fn())> = vec![
        ("SkippingReversals_KeepsTheResult_AndSavesNodes", skipping_reversals),
        ("ATurnRightAfterAStep_IsFound_WhenItEndsTheWindow", turn_after_a_step),
        ("MergingIdenticalItems_FindsTheShorterWayToASwappedRoom", merging_identical_items),
        ("ATimeLimit_StopsAndKeepsAValidSolution", time_limit_stops),
        ("ATimeLimit_CutsALongWindowShort", time_limit_cuts_a_long_window),
        ("Improvements_AreReportedAsFound_AndKnownWindowsAreNotSearchedAgain", improvements_reported),
        ("EveryWindow_IsReported_WithHowFarItGot", every_window_reported),
        ("SpreadOrder_SeedsEvenly_ThenSplitsTheWidestGap", spread_order),
        ("PerWindowLimits_StopAWindow_NotTheRun", per_window_limits),
        ("TheMemoryLimit_ChargesAWindowOnlyForItsOwnStates", memory_limit_own_states),
    ];
    for (name, body) in singles {
        trials.push(case(format!("{CLASS}::{name}"), body));
    }

    trials.push(ignorable(format!("{CLASS}::TheWindowClock_CountsWork_NotWaiting"), window_clock));
    trials.push(case(format!("{CLASS}::KnownWindows_AreSkipped_AndAShortcutIsSavedAtOnce"), known_windows));
    for (name, window) in [("hole", 18), ("linux", 18)] {
        trials.push(case(
            format!("{CLASS}::AStrideOfS_AtWPlusS_FindsWhatEveryWindowOfW_Finds::{name},{window}"),
            move || stride_of_s(name, window),
        ));
    }

    trials.push(case(format!("{CLASS}::AStride_StillCoversTheEnd"), stride_covers_the_end));
    trials.push(case(format!("{CLASS}::StateStore_Clear_ForgetsEverything_FullOrSparse"), store_clear));
    run(trials);
}

/// The shortcuts the optimiser found on the corpus (docs/003), at window 18:
/// the result pinned exactly, the work as an upper bound, and the same node for
/// node on several threads.
fn corpus_shortcuts(name: &str, bundled: usize, expected: usize, max_nodes: i64) {
    let level = load(name);
    let original = solution(name);
    assert_eq!(bundled, original.len(), "{name}: the bundled solution changed");

    let options = WindowOptions { window: 18, ..WindowOptions::default() };
    let serial = optimize(&level, &original, &options);
    let parallel = optimize(&level, &original, &WindowOptions { threads: 8, ..options });

    assert_eq!(expected, serial.moves.len(), "{name}: {} moves", serial.moves.len());
    assert!(solves(&level, &serial.moves), "{name}: the result does not replay");
    assert!(serial.nodes_explored <= max_nodes, "{name}: {} nodes, pinned {max_nodes}", serial.nodes_explored);

    assert_eq!(serial.moves, parallel.moves, "{name}: threads changed the result");
    assert_eq!(serial.nodes_explored, parallel.nodes_explored, "{name}: threads changed the work");
    assert_eq!(serial.windows_searched, parallel.windows_searched, "{name}: threads changed the windows searched");
}

/// Skipping reversals keeps the answer and saves work (linux 657,317 -> 573,234 nodes at window 18).
fn skipping_reversals() {
    let level = load("linux");
    let original = solution("linux");
    let options = WindowOptions { window: 18, threads: 4, ..WindowOptions::default() };

    let skipping = optimize(&level, &original, &options);
    let plain = optimize(&level, &original, &WindowOptions { skip_reversals: false, ..options });

    assert_eq!(plain.moves.len(), skipping.moves.len());
    assert!(
        (skipping.nodes_explored as f64) < plain.nodes_explored as f64 * 0.95,
        "{} vs {}",
        skipping.nodes_explored,
        plain.nodes_explored
    );
}

/// The one reversal the main solver skips and a window must not: turning round
/// straight after a horizontal step, as the window's last move.
fn turn_after_a_step() {
    let level = Arc::new(ff_testkit::micro_level("exit-detour").build());
    let mut room = Room::new(level.clone()).unwrap();
    let start = room.capture();
    assert!(room.apply_move('l') && room.last_move_was_fast() && !room.last_move_was_turn(), "l should be a fast step");
    assert!(room.apply_move('r') && room.last_move_was_turn(), "r should be a turn");
    let target = room.capture();

    let optimizer = WindowOptimizer::new(level, None);
    assert_eq!(Some("lr".to_string()), optimizer.shortcut(&start, &target, 2, None, 2_000_000).unwrap());
    let plain = WindowOptions { skip_reversals: false, ..WindowOptions::default() };
    assert_eq!(Some("lr".to_string()), optimizer.shortcut(&start, &target, 2, Some(&plain), 2_000_000).unwrap());
    assert_eq!(None, optimizer.shortcut(&start, &target, 1, None, 2_000_000).unwrap());
}

/// Two rooms that differ only in which identical block is which are the same
/// room to the physics; merged, a window ending in the second takes the shorter
/// way to the first and splices it in; kept apart, the two never match.
fn merging_identical_items() {
    let level = Arc::new(ff_testkit::micro_level("identical-blocks").build());
    let (to_first, to_swapped, first) = find_swapped_pair(&level, 40);
    let finish = shortest_finish(&level, &first, 40);
    let padded = format!("{to_swapped}{finish}");
    assert!(solves(&level, &padded), "the swapped room should finish the same way");

    // The window itself: breadth first proved the swapped room exactly
    // unreachable in fewer moves, so only the merged match finds the way.
    let mut room = Room::new(level.clone()).unwrap();
    let start = room.capture();
    for m in to_swapped.chars() {
        room.apply_move(m);
    }

    let swapped = room.capture();
    let optimizer = WindowOptimizer::new(level.clone(), None);
    let limit = to_swapped.len() as i32 - 1;
    let shortcut = optimizer.shortcut(&start, &swapped, limit, None, 2_000_000).unwrap();
    let shortcut = shortcut.expect("merged: no shorter way to the swapped room");
    assert_eq!(to_first.len(), shortcut.len());
    let apart = WindowOptions { merge_identical_items: false, ..WindowOptions::default() };
    assert_eq!(None, optimizer.shortcut(&start, &swapped, limit, Some(&apart), 2_000_000).unwrap());

    // And the whole optimiser splices it in.
    let merged = optimizer
        .optimize(&padded, &WindowOptions { window: to_swapped.len() as i32, ..WindowOptions::default() })
        .unwrap();
    assert!(solves(&level, &merged.moves));
    assert!(merged.moves.len() <= to_first.len() + finish.len(), "merged: {} -> {}", padded.len(), merged.moves.len());
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// Breadth first over exact states: the first state whose room was already
/// reached with identical items the other way round. Returns the paths to both
/// and the earlier one's room.
fn find_swapped_pair(level: &Arc<Level>, max_depth: usize) -> (String, String, RoomSnapshot) {
    let mobile = LevelReduction::compute(level).unwrap().mobile_models;
    let mut codec = StateKeyCodec::new(level, &mobile);
    codec.set_canonical(true);
    let mut room = Room::new(level.clone()).unwrap();
    let mut wide = vec![0u8; mobile.len() * 5];
    let mut compact = vec![0u8; codec.compact_size()];
    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let count = room.get_move_symbols(&mut symbols);

    let mut keys = |room: &Room| -> (String, String) {
        room.write_state_key_for(&mut wide, &mobile);
        codec.encode(&wide, &mut compact);
        (hex(&wide), hex(&compact))
    };

    let (start_exact, start_canonical) = keys(&room);
    let mut seen: HashSet<String> = HashSet::from([start_exact.clone()]);
    let mut first_by_room: HashMap<String, (String, String, RoomSnapshot)> = HashMap::new();
    first_by_room.insert(start_canonical, (start_exact, String::new(), room.capture()));
    let mut frontier: Vec<(RoomSnapshot, String)> = vec![(room.capture(), String::new())];
    let mut depth = 0;
    while depth < max_depth && !frontier.is_empty() {
        let mut next: Vec<(RoomSnapshot, String)> = Vec::new();
        for (state, path) in &frontier {
            for &symbol in &symbols[..count] {
                room.restore_from(state);
                if !room.apply_move(symbol) || !room.is_solvable() || room.is_solved() {
                    continue;
                }

                let (exact, canonical) = keys(&room);
                if !seen.insert(exact.clone()) {
                    continue;
                }

                let extended = format!("{path}{symbol}");
                // Strictly sooner: at the same depth there is nothing to shorten.
                if let Some((first_exact, first_path, first_state)) = first_by_room.get(&canonical) {
                    if first_path.len() < path.len() + 1 {
                        assert_ne!(first_exact, &exact);
                        return (first_path.clone(), extended, first_state.clone());
                    }
                } else {
                    first_by_room.insert(canonical, (exact, extended.clone(), room.capture()));
                }

                next.push((room.capture(), extended));
            }
        }

        frontier = next;
        depth += 1;
    }

    panic!("{}: no two rooms within {max_depth} moves differ only in which identical item is which", level.name);
}

/// Breadth first from `from` to a solved room.
fn shortest_finish(level: &Arc<Level>, from: &RoomSnapshot, max_depth: usize) -> String {
    let mut room = Room::new(level.clone()).unwrap();
    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let count = room.get_move_symbols(&mut symbols);
    let mut key = vec![0u8; room.state_key_size()];
    let mut seen: HashSet<String> = HashSet::new();
    let mut frontier: Vec<(RoomSnapshot, String)> = vec![(from.clone(), String::new())];
    let mut depth = 0;
    while depth < max_depth && !frontier.is_empty() {
        let mut next = Vec::new();
        for (state, path) in &frontier {
            for &symbol in &symbols[..count] {
                room.restore_from(state);
                if !room.apply_move(symbol) || !room.is_solvable() {
                    continue;
                }

                if room.is_solved() {
                    return format!("{path}{symbol}");
                }

                room.write_state_key(&mut key);
                if seen.insert(hex(&key)) {
                    next.push((room.capture(), format!("{path}{symbol}")));
                }
            }
        }

        frontier = next;
        depth += 1;
    }

    panic!("{}: no finish within {max_depth} moves", level.name);
}

/// A time limit already passed: nothing searched, the input back unchanged, marked as cut short.
fn time_limit_stops() {
    let level = load("cannons");
    let original = solution("cannons");
    let result = optimize(
        &level,
        &original,
        &WindowOptions { window: 10, threads: 4, time_limit: Some(Duration::ZERO), ..WindowOptions::default() },
    );

    assert!(result.timed_out);
    assert_eq!(original, result.moves);
    assert_eq!(0, result.windows_searched);
}

/// The time limit also stops a window already being searched. A window cut
/// short is not counted as searched, so not as barren.
fn time_limit_cuts_a_long_window() {
    let level = load("corals");
    let original = solution("corals");
    let clock = Instant::now();
    let result = optimize(
        &level,
        &original,
        &WindowOptions {
            window: 60,
            node_limit: i64::MAX,
            threads: 2,
            time_limit: Some(Duration::from_millis(300)),
            ..WindowOptions::default()
        },
    );

    assert!(result.timed_out);
    assert_eq!(original, result.moves);
    assert!(clock.elapsed() < Duration::from_secs(20), "took {:?}", clock.elapsed());
}

fn padded_cannons(level: &Level) -> (String, String) {
    let original = solution("cannons");
    let u = &level.units[0];
    let turn = format!("{}{}{}{}", u.left, u.right, u.left, u.right);
    let padded = format!("{}{turn}{}", &original[..10], &original[10..]);
    (original, padded)
}

/// Every shortened solution is handed out as it is found, each one valid and
/// shorter than the last, ending with the result. And a later round searches
/// only the windows a splice changed: the rest are known.
fn improvements_reported() {
    let level = load("cannons");
    let (original, padded) = padded_cannons(&level);
    assert!(solves(&level, &padded), "turning on the spot twice should be a no-op");

    let reported: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = reported.clone();
    let result = optimize(
        &level,
        &padded,
        &WindowOptions {
            window: 8,
            improved: Some(Arc::new(move |m: &str| sink.lock().unwrap().push(m.to_string()))),
            ..WindowOptions::default()
        },
    );

    let reported = reported.lock().unwrap();
    assert_eq!(original.len(), result.moves.len());
    assert!(!reported.is_empty());
    assert_eq!(&result.moves, reported.last().unwrap());
    for (i, r) in reported.iter().enumerate() {
        assert!(solves(&level, r), "report {i} does not replay");
        let previous = if i == 0 { padded.len() } else { reported[i - 1].len() };
        assert!(r.len() < previous);
    }

    // Pass 1 searches every full window; the last pass only those a splice touched.
    let windows = (padded.len() - 8 + 1) as i32;
    assert!(result.passes > 1);
    assert!(
        result.windows_searched < windows + (result.passes - 1) * 40,
        "{} windows searched in {} passes",
        result.windows_searched,
        result.passes
    );
}

/// Every window searched is reported once, with a bound that says how far it
/// got. A shortcut's bound is its length. A window ruled out reaches its own
/// length. A window stopped by the node limit reports the f it had reached.
fn every_window_reported() {
    let level = load("cannons");
    let (_, padded) = padded_cannons(&level);

    let (reports, done) = collector();
    let result = optimize(
        &level,
        &padded,
        &WindowOptions { window: 8, threads: 4, window_done: Some(done), ..WindowOptions::default() },
    );

    let reports = taken(&reports);
    assert_eq!(result.windows_searched as usize, reports.len());

    // Pass 1: one full-length window per start, the last one ending at the end.
    let mut first: Vec<&WindowReport> = reports.iter().filter(|r| r.pass == 1).collect();
    first.sort_by_key(|r| r.start);
    assert_eq!(padded.len() - 8 + 1, first.len());
    assert!(first.iter().all(|r| r.length() == 8), "every window is full length");
    assert_eq!(padded.len() as i32, first.last().unwrap().end);
    assert_eq!(result.nodes_explored, reports.iter().map(|r| r.nodes).sum::<i64>());
    assert!(reports.iter().any(|r| r.outcome == WindowOutcome::Shortcut), "the padding should be found");
    for r in &reports {
        match r.outcome {
            WindowOutcome::Shortcut => assert!(r.bound < r.length(), "[{}..{}]", r.start, r.end),
            WindowOutcome::NoShortcut => assert_eq!(r.length(), r.bound, "[{}..{}]", r.start, r.end),
            other => panic!("[{}..{}] {other} without a node or time limit", r.start, r.end),
        }
    }

    // A budget of one expansion stops every window that needs more.
    let (capped, done) = collector();
    optimize(
        &level,
        &padded,
        &WindowOptions { window: 8, node_limit: 1, window_done: Some(done), ..WindowOptions::default() },
    );
    let stopped: Vec<WindowReport> =
        taken(&capped).into_iter().filter(|r| r.outcome == WindowOutcome::NodeLimit).collect();
    assert!(!stopped.is_empty());
    assert!(
        stopped.iter().all(|r| r.nodes == 1 && r.bound < r.length() && r.stored > 0),
        "a capped window reports its f, its one node and its table"
    );
}

/// The spread order takes every window once; its first ones, one per thread,
/// sit at 1/5, 2/5, 3/5 and 4/5; each later one is the middle of the widest
/// stretch not yet taken.
fn spread_order() {
    let order = WindowOptimizer::spread_order(100, 4);
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!((0..100).collect::<Vec<_>>(), sorted);
    assert_eq!(vec![20, 40, 60, 80], order[..4].to_vec());
    assert_eq!(
        vec![9, 30, 50, 70, 90],
        order[4..9].to_vec(),
        "then the middles of the five stretches, widest first, then left to right"
    );

    // After any prefix, the widest open stretch is at most about twice the narrowest.
    for taken in 9..60 {
        let mut points: Vec<i64> = order[..taken].iter().map(|&p| p as i64).collect();
        points.push(-1);
        points.push(100);
        points.sort();
        let gaps: Vec<i64> = points.windows(2).map(|w| w[1] - w[0] - 1).collect();
        let (min, max) = (*gaps.iter().min().unwrap(), *gaps.iter().max().unwrap());
        assert!(max <= 2 * min + 2, "after {taken}: {gaps:?}");
    }

    assert_eq!(vec![0], WindowOptimizer::spread_order(1, 4));
    assert!(WindowOptimizer::spread_order(0, 4).is_empty());
}

/// The per-window limits stop a window as the node limit does: reported with
/// the bound reached, counted as searched, and the run goes on to the next
/// window. The order of the windows does not change the result.
fn per_window_limits() {
    let level = load("hole");
    let original = solution("hole");

    let limits = [
        (WindowOptions { window_memory_limit: Some(1), ..WindowOptions::default() }, WindowOutcome::MemoryLimit),
        (
            WindowOptions { window_time_limit: Some(Duration::ZERO), ..WindowOptions::default() },
            WindowOutcome::WindowTimeLimit,
        ),
    ];
    for (limit, expected) in limits {
        let (reports, done) = collector();
        let result = optimize(
            &level,
            &original,
            &WindowOptions { window: 18, node_limit: i64::MAX, threads: 4, window_done: Some(done), ..limit },
        );

        let reports = taken(&reports);
        assert!(!result.timed_out, "{expected}: the run itself must not stop");
        assert_eq!(result.windows_searched as usize, reports.len());
        let cut: Vec<&WindowReport> = reports.iter().filter(|r| r.outcome == expected).collect();
        assert!(!cut.is_empty(), "{expected}: some window should need more than that");
        assert!(
            cut.iter().all(|r| r.hit_limit() && r.bound < r.length() && r.nodes >= 4096),
            "{expected}: stopped at the first check, with its bound"
        );
    }

    let sequential = optimize(&level, &original, &WindowOptions { window: 18, threads: 4, ..WindowOptions::default() });
    let spread = optimize(
        &level,
        &original,
        &WindowOptions { window: 18, threads: 4, order: WindowOrder::Spread, ..WindowOptions::default() },
    );
    assert_eq!(sequential.moves, spread.moves);
    assert_eq!(sequential.nodes_explored, spread.nodes_explored);
    assert_eq!(sequential.windows_searched, spread.windows_searched);
}

/// The memory limit charges a window for the states it stored itself: on one
/// thread, a window that needed more than the limit leaves a big table behind;
/// the small windows after it must still run to the end.
fn memory_limit_own_states() {
    // hole at window 20: three windows store over 16,384 states, which grows a
    // worker's table to two chunks (more than this limit), and dozens store
    // 4,096-8,192, which fit in it many times over.
    let level = load("hole");
    let original = solution("hole");
    const LIMIT: i64 = 512 * 1024;

    let run = |limit: Option<i64>| -> Vec<WindowReport> {
        let (reports, done) = collector();
        optimize(
            &level,
            &original,
            &WindowOptions {
                window: 20,
                node_limit: i64::MAX,
                threads: 1,
                window_memory_limit: limit,
                window_done: Some(done),
                ..WindowOptions::default()
            },
        );
        taken(&reports)
    };

    let free: HashMap<i32, WindowReport> =
        run(None).into_iter().filter(|r| r.pass == 1).map(|r| (r.start, r)).collect();
    let limited: Vec<WindowReport> = run(Some(LIMIT)).into_iter().filter(|r| r.pass == 1).collect();

    assert!(
        limited.iter().any(|r| r.outcome == WindowOutcome::MemoryLimit),
        "the biggest windows should need more than 512 KB"
    );
    let mut small = 0;
    for r in &limited {
        let unlimited = &free[&r.start];
        if (unlimited.stored as i64) * 64 < LIMIT {
            small += 1;
            assert_eq!(
                unlimited.outcome, r.outcome,
                "[{}..{}] needs {} states but was stopped",
                r.start, r.end, unlimited.stored
            );
        }
    }

    assert!(small > 400, "{small}");
    assert!(
        limited
            .iter()
            .skip_while(|r| r.outcome != WindowOutcome::MemoryLimit)
            .skip(1)
            .any(|r| r.nodes >= 4096 && r.outcome == WindowOutcome::NoShortcut),
        "a window big enough to be checked must still finish after a big one"
    );
}

/// The per-window time limit is charged in the thread's processor time: a
/// thread that waits uses none of it, and one that works uses it.
fn window_clock() -> Result<Completion, ff_testkit::Failed> {
    if !cfg!(windows) {
        // C#: Inconclusive off Windows. The Rust ThreadClock reads real thread
        // time on Unix too, but the test keeps C#'s scope.
        return inconclusive("thread time is read on Windows only");
    }

    let before = ThreadClock::now();
    std::thread::sleep(Duration::from_millis(400));
    let slept = ThreadClock::now() - before;
    if slept >= 100 * 10_000 {
        return Err(format!("a sleeping thread used {} ms", slept / 10_000).into());
    }

    // Busy until it has used 100 ms; on a loaded machine that takes longer by
    // the clock, which is the point.
    let before = ThreadClock::now();
    let wall = Instant::now();
    let mut x = 0.0f64;
    while ThreadClock::now() - before < 100 * 10_000 && wall.elapsed() < Duration::from_secs(20) {
        x += (x + 1.0).sqrt();
    }

    if wall.elapsed() >= Duration::from_secs(20) {
        return Err(format!("a busy thread's time did not advance ({x})").into());
    }

    Ok(Completion::Completed)
}

/// What a resumed run relies on: a window reported with an id is skipped when
/// that id is known barren, and the solution found is reported the moment its
/// window finds it, before the round ends.
fn known_windows() {
    let level = load("cannons");
    let (original, padded) = padded_cannons(&level);

    let (first, done) = collector();
    let saved: Arc<Mutex<Vec<String>>> = Arc::default();
    let progress: Arc<Mutex<Vec<String>>> = Arc::default();
    let (saved_sink, progress_sink) = (saved.clone(), progress.clone());
    optimize(
        &level,
        &padded,
        &WindowOptions {
            window: 8,
            window_done: Some(done),
            improved: Some(Arc::new(move |m: &str| saved_sink.lock().unwrap().push(m.to_string()))),
            progress: Some(Arc::new(move |p: &str| progress_sink.lock().unwrap().push(p.to_string()))),
            ..WindowOptions::default()
        },
    );
    let progress = progress.lock().unwrap();
    let found = progress.iter().position(|p| p.contains("found so far"));
    assert!(found.is_some(), "the shortcut should be saved before the round ends");
    let round = progress.iter().position(|p| p.starts_with("  pass 1:")).unwrap();
    assert!(found.unwrap() < round);
    assert!(saved.lock().unwrap().iter().all(|m| solves(&level, m)));

    // A second run that knows every barren window of the first searches only the rest.
    let first = taken(&first);
    let barren: Arc<HashSet<String>> =
        Arc::new(first.iter().filter(|r| r.outcome == WindowOutcome::NoShortcut).map(|r| r.id.clone()).collect());
    let (second, done) = collector();
    let known = barren.clone();
    let again = optimize(
        &level,
        &padded,
        &WindowOptions {
            window: 8,
            window_done: Some(done),
            is_known_barren: Some(Arc::new(move |id: &str| known.contains(id))),
            ..WindowOptions::default()
        },
    );
    let second = taken(&second);
    assert!(!second.iter().any(|r| barren.contains(&r.id)), "a known window was searched again");
    assert_eq!(original.len(), again.moves.len());
    assert!(second.len() < first.len());
}

/// Windows of W + s on a stride of s contain every window of W, so they find at
/// least what a stride of 1 at W finds (what `improve --grow` relies on).
fn stride_of_s(name: &str, window: i32) {
    let level = load(name);
    let original = solution(name);
    let dense = optimize(&level, &original, &WindowOptions { window, threads: 8, ..WindowOptions::default() });
    let sparse = optimize(
        &level,
        &original,
        &WindowOptions { window: window + 4, stride: 4, threads: 8, ..WindowOptions::default() },
    );

    assert!(dense.moves.len() < original.len(), "{name}: the dense run should find something");
    assert!(
        sparse.moves.len() <= dense.moves.len(),
        "{name}: stride 4 at {} found less than stride 1 at {window}",
        window + 4
    );
    assert!(solves(&level, &sparse.moves));
}

/// With a stride, the windows step by it, and the last full window is searched
/// even off the stride, so the end of the solution is covered.
fn stride_covers_the_end() {
    let level = load("cannons");
    let original = solution("cannons");
    let (reports, done) = collector();
    optimize(
        &level,
        &original,
        &WindowOptions { window: 10, stride: 7, window_done: Some(done), ..WindowOptions::default() },
    );

    let last = original.len() as i32 - 10;
    let mut expected: Vec<i32> = (0..=last / 7).map(|k| k * 7).collect();
    if last % 7 != 0 {
        expected.push(last);
    }

    let reports = taken(&reports);
    let mut starts: Vec<i32> = reports.iter().filter(|r| r.pass == 1).map(|r| r.start).collect();
    starts.sort();
    assert_eq!(expected, starts);
    assert!(reports.iter().all(|r| r.length() == 10));
}

/// Clearing a store that holds few states in a large table zeroes only their
/// chains; either way, nothing stored before may be found after.
fn store_clear() {
    let mut store = StateStore::with_buckets(4, 16);
    let key = |i: i32| i.to_le_bytes();

    for i in 0..100_000 {
        store.find_or_add(&key(i)).unwrap();
    }

    store.clear(); // full: the table is about as big as the count
    assert_eq!(0, store.count());

    for size in [3, 50, 1_000] {
        for i in 0..size {
            let (_, added) = store.find_or_add(&key(i * 7919)).unwrap();
            assert!(added, "key {i} survived a clear");
        }

        store.clear(); // sparse: a few states in a table grown for 100 k
        assert_eq!(0, store.count());
    }

    for i in 0..100_000 {
        let (_, added) = store.find_or_add(&key(i)).unwrap();
        assert!(added, "key {i} survived a clear");
    }
}
