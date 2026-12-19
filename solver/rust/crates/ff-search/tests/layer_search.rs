//! The layer search (`layer_search`, solver/docs/050, 051) against the full-state
//! oracle, and layer by layer against a plain breadth-first search on A*'s keys.

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use common::micro_fuzzer;
use common::reference_bfs;
use ff_physics::{Level, LvlFormat, Room, SolutionValidator};
use ff_search::exit_heuristic::ExitHeuristic;
use ff_search::layer_search::{LayerOptions, LayerResult, Outcome, number::StateNumber, solve};
use ff_search::level_reduction::LevelReduction;
use ff_search::memory_guard::MemoryGuard;
use ff_search::memory_status::MemorySample;
use ff_search::relaxed_distance::RelaxedDistance;
use ff_search::solver_key::SolverKey;
use ff_search::stuck_detector::{Probe, StuckDetector};
use ff_testkit::{Trial, case, known_bug_if, run};

const CLASS: &str = "LayerSearchTests";

/// Large enough to drop nothing but dead ends.
const FAR: i32 = 10_000;

const CORPUS: [&str; 5] = ["start", "wc", "noground", "cannons", "submarine"];

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for micro in ff_testkit::micro_levels() {
        let trial = case(format!("{CLASS}::Micro_FindsTheOptimum::{}", micro.name), || {
            finds_the_optimum(&Arc::new(micro.build()), reference_bfs::for_level(micro).optimum(), &micro.name);
        });
        trials.push(known_bug_if(micro.known_bug("matrix:astar").is_some(), trial));
        trials.push(case(format!("{CLASS}::Micro_EveryLayerIsComplete::{}", micro.name), || {
            let level = Arc::new(micro.build());
            let reduction = LevelReduction::compute(&level).unwrap();
            same_layers(&level, &reduction, FAR, &micro.name);
        }));
    }

    for name in CORPUS {
        trials.push(case(format!("{CLASS}::Corpus_EveryLayerIsComplete::{name}"), move || {
            let level = common::load(name);
            let known = common::solution(name);
            let reduction = LevelReduction::verified(&level, Some(&known)).unwrap();
            let optimum = same_layers(&level, &reduction, known.len() as i32, name).expect("the recorded solution");
            same_layers(&level, &reduction, optimum - 1, name);
        }));
    }

    for name in CORPUS {
        trials.push(case(format!("{CLASS}::Corpus_ForgettingChangesNoAnswer::{name}"), move || forgetting(name)));
    }

    trials.push(case(format!("{CLASS}::Turns_TheWayAFishFacesDecidesTheWayRound"), the_way_round));
    trials.push(case(format!("{CLASS}::Fuzz_FindsTheOptimum"), || fuzz(20261218, false)));
    trials.push(case(format!("{CLASS}::Fuzz_FindsTheOptimum_IdenticalItems"), || fuzz(20261219, true)));
    trials.push(case(format!("{CLASS}::Limits_StopItWithoutAClaim"), limits));
    trials.push(case(format!("{CLASS}::Numbers_FitEveryLevel"), numbers_fit));
    run(trials);
}

/// Rooms that a fish goes up through, and each way it can face at the start: the only
/// shortest solution, and one that goes round the first block on the other side.
fn the_way_round() {
    // One block, and the way round it is as long on both sides but for the turn.
    let one = "X.......X\nX...X...X\nX.......X\nXXXsssXXX\nXXXXXXXXX\n";
    // Two, with a gap between them that only just lets the fish through. So it has to go
    // back, and needs one turn whichever way it faces, or two if it starts with one.
    let two = "XX.......XX\nXX...X...XX\nXX.......XX\nXXXX...XXXX\nXX.......XX\nXX...X...XX\nXX.......XX\n\
               XXXXsssXXXX\nXXXXXXXXXXX\n";
    for (name, rows, facing, (shortest, turns), (other, other_turns)) in [
        ("one block", one, '<', ("ulluu", 0), ("urrruu", 1)),
        ("one block", one, '>', ("urruu", 0), ("ullluu", 1)),
        ("two blocks", two, '<', ("ulluurrruurruu", 1), ("urrruullluulluu", 2)),
        ("two blocks", two, '>', ("urruullluulluu", 1), ("ullluurrruurruu", 2)),
    ] {
        let what = format!("{name}, facing {facing}");
        let text = format!("# s: fish_small {facing}\n{rows}");
        let level = Arc::new(Level::build(&LvlFormat::parse("way-round", &text).unwrap().json).unwrap());
        let reduction = LevelReduction::compute(&level).unwrap();
        let optimum = shortest.len() as i32;
        for threads in [1, 4] {
            for bound in [optimum, optimum + 1, FAR] {
                let options = LayerOptions { bound, threads, ..LayerOptions::default() };
                let r = solve(&level, &reduction, &options).unwrap();
                assert_replays(&level, &r, &what);
                assert_eq!(r.moves.as_deref(), Some(shortest), "{what}, bound {bound}");
            }

            let options = LayerOptions { bound: optimum - 1, threads, ..LayerOptions::default() };
            let r = solve(&level, &reduction, &options).unwrap();
            assert_eq!((r.outcome, r.least_moves), (Outcome::Exhausted, optimum), "{what}");
        }

        // The other way round works too, and takes one move more: the turn.
        assert_eq!(other.len(), shortest.len() + 1, "{what}");
        assert_eq!(turns_in(&level, shortest), turns, "{what}: {shortest}");
        assert_eq!(turns_in(&level, other), other_turns, "{what}: {other}");
        for bound in [optimum - 1, optimum, FAR] {
            let found = same_layers(&level, &reduction, bound, &what);
            assert_eq!(found, (bound >= optimum).then_some(optimum), "{what}, bound {bound}: the plain search");
        }
    }
}

/// Replays a solution and counts the moves that only turn a fish.
fn turns_in(level: &Arc<Level>, moves: &str) -> usize {
    let mut room = Room::new(Arc::clone(level)).unwrap();
    assert!(SolutionValidator::validate(&mut room, moves).solved, "{moves} does not solve it");
    let mut room = Room::new(Arc::clone(level)).unwrap();
    moves.chars().filter(|&m| room.apply_move(m) && room.last_move_was_turn()).count()
}

/// Tables too small for the states: some are stored again, and the answers stay.
fn forgetting(name: &str) {
    let level = common::load(name);
    let known = common::solution(name);
    let reduction = LevelReduction::verified(&level, Some(&known)).unwrap();
    let optimum = known.len() as i32;
    for bound in [optimum - 1, optimum] {
        let all = solve(&level, &reduction, &exact(bound, 1)).unwrap();
        let mut again = 0;
        // Room for about a half and a tenth of the states, at two bytes each or more.
        for (part, threads) in [(2, 1), (2, 4), (10, 1), (10, 4)] {
            let table = Some(2 * all.stored / part);
            let options =
                LayerOptions { main_table: table, main_layouts: 1 << 14, forget: true, ..exact(bound, threads) };
            let r = solve(&level, &reduction, &options).unwrap();
            let what = format!("{name} within {bound}, 1/{part} of the states, {threads} threads");
            if bound == optimum {
                assert_replays(&level, &r, &what);
            }

            assert_eq!((r.outcome, r.least_moves), (all.outcome, all.least_moves), "{what}");
            assert_eq!(r.layouts, all.layouts, "{what}");
            // Every layer has at least the states it has otherwise.
            assert!(r.layers.iter().zip(&all.layers).all(|(a, b)| a >= b), "{what}");
            again += r.layers.iter().sum::<u64>() - all.layers.iter().sum::<u64>();
        }

        assert!(again > 0, "{name} within {bound}: nothing was forgotten");
    }
}

/// The options that make the numbers of states independent of the threads.
fn exact(bound: i32, threads: usize) -> LayerOptions {
    LayerOptions { bound, threads, skip_reversals: false, stuck_probation: 0, ..LayerOptions::default() }
}

fn assert_replays(level: &Arc<Level>, result: &LayerResult, what: &str) {
    let moves = result.moves.as_deref().unwrap_or_else(|| panic!("{what}: no moves ({})", result.status));
    let mut room = Room::new(Arc::clone(level)).unwrap();
    assert!(SolutionValidator::validate(&mut room, moves).solved, "{what}: {moves} does not solve it");
    assert_eq!((result.outcome, result.least_moves), (Outcome::Solved, moves.len() as i32), "{what}");
}

/// With the default options, bounded by the optimum, above it and below it.
fn finds_the_optimum(level: &Arc<Level>, optimum: Option<i32>, what: &str) {
    let reduction = LevelReduction::compute(level).unwrap();
    let search =
        |bound, threads| solve(level, &reduction, &LayerOptions { bound, threads, ..LayerOptions::default() }).unwrap();
    for threads in [1, 5] {
        let Some(optimum) = optimum else {
            let r = search(FAR, threads);
            assert_eq!((r.outcome, r.moves), (Outcome::Exhausted, None), "{what}: no solution exists");
            continue;
        };

        for bound in [optimum, optimum + 3, FAR] {
            let r = search(bound, threads);
            assert_replays(level, &r, what);
            assert_eq!(r.least_moves, optimum, "{what}, bound {bound}");
        }

        if optimum > 0 {
            let r = search(optimum - 1, threads);
            assert_eq!((r.outcome, r.least_moves), (Outcome::Exhausted, optimum), "{what}");
            assert_eq!(r.status, format!("no solution within {} moves", optimum - 1));
        }
    }
}

/// Where everything is but for how the fish face, how they face, and the layer.
type Found = (Vec<u8>, u32, i32);

/// A plain search: rooms restored from snapshots, A*'s keys in ordinary hash maps, one
/// thread.
struct Plain<'a> {
    level: &'a Arc<Level>,
    mobile: &'a [usize],
    bound: i32,
    codec: &'a SolverKey,
    heuristic: ExitHeuristic,
    stuck: StuckDetector,
    probe: Probe,
    wide: Vec<u8>,
    room: Room,
    symbols: Vec<char>,
}

impl<'a> Plain<'a> {
    fn new(level: &'a Arc<Level>, reduction: &'a LevelReduction, codec: &'a SolverKey, bound: i32) -> Plain<'a> {
        let mobile = &reduction.mobile_models;
        let mut stuck = StuckDetector::new(level, reduction, mobile).unwrap();
        stuck.set_canonical(true);
        let room = Room::new(Arc::clone(level)).unwrap();
        let mut symbols = vec!['\0'; room.move_symbol_count()];
        let count = room.get_move_symbols(&mut symbols);
        symbols.truncate(count);
        Plain {
            level,
            mobile,
            bound,
            codec,
            heuristic: ExitHeuristic::new(level, reduction),
            probe: stuck.new_probe(),
            stuck,
            wide: vec![0; reduction.state_key_size()],
            room,
            symbols,
        }
    }

    /// The key of the room with all fish facing right, and how they do face. A fish
    /// that is gone faces no way.
    fn split(&self) -> (Vec<u8>, u32) {
        let mut models = self.room.models().to_vec();
        let mut facing = 0;
        for (i, unit) in self.level.units.iter().enumerate() {
            let m = &mut models[unit.model];
            facing |= u32::from(m.is_left && !m.is_lost) << i;
            m.is_left = false;
        }

        let mut key = vec![0; self.codec.compact_size()];
        self.codec.encode_models(&models, &mut key);
        (key, facing)
    }

    /// Whether the room may still be solved within the bound, `layer` moves in.
    fn is_open(&mut self, layer: i32) -> bool {
        let left = self.bound - layer;
        let h = self.heuristic.estimate(&self.room);
        if !self.room.is_solvable() || self.room.cannot_move() || h >= RelaxedDistance::UNREACHABLE || h > left {
            return false;
        }

        self.room.write_state_key_for(&mut self.wide, self.mobile);
        let verdict = self.stuck.layout_verdict(&self.room, &self.wide, &mut self.probe);
        h == 0 || (0..=left).contains(&self.stuck.evaluate(&verdict, &self.room, h, true))
    }

    /// Every turn a move of its own, and every state stored: whether each of them is on
    /// a solution of the length found.
    fn every_state(mut self) -> (HashMap<Found, bool>, Option<i32>) {
        let (key, facing) = self.split();
        let mut seen = HashMap::from([((key.clone(), facing), 0)]);
        let mut layer = vec![((key, facing, 0), self.room.capture())];
        // Per layer, its states and the numbers of their successors in the next.
        let mut layers: Vec<Vec<(Found, Vec<usize>)>> = Vec::new();
        let mut solving = HashSet::new();
        while !layer.is_empty() {
            let g = layers.len() as i32;
            let (mut states, mut next, mut numbers) = (Vec::new(), Vec::new(), HashMap::new());
            for (n, (found, state)) in layer.into_iter().enumerate() {
                let mut successors = Vec::new();
                for symbol in if g < self.bound { self.symbols.clone() } else { Vec::new() } {
                    self.room.restore_from(&state);
                    if !self.room.apply_move(symbol) {
                        continue;
                    }

                    if self.room.is_solved() {
                        solving.insert(n);
                    } else if self.is_open(g + 1) {
                        let (key, facing) = self.split();
                        if *seen.entry((key.clone(), facing)).or_insert(g + 1) == g + 1 {
                            let number = *numbers.entry((key.clone(), facing)).or_insert_with(|| {
                                next.push(((key, facing, g + 1), self.room.capture()));
                                next.len() - 1
                            });
                            successors.push(number);
                        }
                    }
                }

                states.push((found, successors));
            }

            layers.push(states);
            if !solving.is_empty() {
                break;
            }

            layer = next;
        }

        let optimum = (!solving.is_empty()).then_some(layers.len() as i32);
        let mut all = HashMap::new();
        let mut on_the_way = solving;
        for states in layers.into_iter().rev() {
            let mut before = HashSet::new();
            let last = all.is_empty();
            for (n, (found, successors)) in states.into_iter().enumerate() {
                let is = if last { on_the_way.contains(&n) } else { successors.iter().any(|s| on_the_way.contains(s)) };
                if is {
                    before.insert(n);
                }

                all.insert(found, is);
            }

            on_the_way = before;
        }

        (all, optimum)
    }

    /// The layer search's own rule (solver/docs/051): a turn only with the step after
    /// it, for two moves, and no state that an earlier one gets to as soon by turning.
    fn without_turns(mut self) -> (HashSet<Found>, Option<i32>) {
        let (key, facing) = self.split();
        let mut seen = HashMap::from([(key.clone(), vec![(facing, 0)])]);
        let mut stored = HashSet::from([(key, facing, 0)]);
        let (mut last, mut layer) = (Vec::new(), vec![self.room.capture()]);
        for g in 0..self.bound {
            if last.is_empty() && layer.is_empty() {
                break;
            }

            let mut next = Vec::new();
            for (state, turning) in last.iter().map(|s| (s, true)).chain(layer.iter().map(|s| (s, false))) {
                for symbol in self.symbols.clone() {
                    self.room.restore_from(state);
                    let before = self.split();
                    let mut moved = self.room.apply_move(symbol);
                    let turned = moved && self.split().0 == before.0;
                    if turned && turning {
                        moved = self.room.apply_move(symbol);
                    }

                    if !moved || turned != turning {
                        continue;
                    }

                    if self.room.is_solved() {
                        return (stored, Some(g + 1));
                    }

                    if !self.is_open(g + 1) {
                        continue;
                    }

                    let (key, facing) = self.split();
                    let kin = seen.entry(key.clone()).or_default();
                    if !kin.iter().any(|&(other, since)| since + turns(other, facing) <= g + 1) {
                        kin.push((facing, g + 1));
                        stored.insert((key, facing, g + 1));
                        next.push(self.room.capture());
                    }
                }
            }

            last = std::mem::replace(&mut layer, next);
        }

        (stored, None)
    }
}

/// Moves it takes to face the other way.
fn turns(one: u32, other: u32) -> i32 {
    (one ^ other).count_ones() as i32
}

/// The size of each layer, without empty ones at the end.
fn sizes<'a>(states: impl Iterator<Item = &'a Found>) -> Vec<u64> {
    let mut sizes = Vec::new();
    for &(_, _, layer) in states {
        let layer = layer as usize;
        sizes.resize(sizes.len().max(layer + 1), 0);
        sizes[layer] += 1;
    }

    sizes
}

/// Every layer must hold as many states as the plain search says it needs, whatever
/// the number of threads and the room in the tables. Equal lengths alone would not show a
/// few lost states.
fn same_layers(level: &Arc<Level>, reduction: &LevelReduction, bound: i32, what: &str) -> Option<i32> {
    // It numbers item layouts as it meets them, so both searches need the same one.
    let mut codec = SolverKey::new(level, &reduction.mobile_models, true);
    codec.set_canonical(true);
    let (mut want, optimum) = Plain::new(level, reduction, &codec, bound).without_turns();
    let (all, same) = Plain::new(level, reduction, &codec, bound).every_state();
    // What was found of the layer after the last depends on the order of the symbols.
    want.retain(|&(_, _, layer)| optimum.is_none_or(|o| layer < o));
    assert_eq!(optimum, same, "{what}, bound {bound}");
    // The states that no other gets to as soon by turning its fish.
    let mut kin: HashMap<&[u8], Vec<(u32, i32)>> = HashMap::new();
    for (key, facing, layer) in all.keys() {
        kin.entry(key).or_default().push((*facing, *layer));
    }

    let is_needed = |(key, facing, layer): &Found| {
        !kin[&key[..]].iter().any(|&(other, since)| other != *facing && since + turns(other, *facing) <= *layer)
    };
    let needed: HashSet<&Found> = all.keys().filter(|f| is_needed(f)).collect();
    let missing = needed.iter().filter(|&&f| !want.contains(f)).count();
    let extra = want.iter().filter(|&f| !needed.contains(f)).count();
    let on_the_way = needed.iter().filter(|&&f| all[f]).count();
    let lost = needed.iter().filter(|&&f| all[f] && !want.contains(f)).count();
    println!(
        "{what}, bound {bound}: {} states, {} needed, {} stored, {missing} missing, {extra} extra, {on_the_way} on a shortest solution, {lost} lost",
        all.len(),
        needed.len(),
        want.len()
    );
    assert_eq!(lost, 0, "{what}, bound {bound}: states of a shortest solution lost");
    let layers = sizes(want.iter());
    // Tables by themselves; growing from 64 lines; too small for good, so that the
    // overflow is used; and both at once.
    // Then a main table made at once, with room and without, and for a single layout
    // and for more than there can be.
    let usual = LayerOptions::default().main_layouts;
    let tables = [
        (None, None, usual),
        (Some((1 << 12, u64::MAX)), None, usual),
        (Some((1 << 12, 1 << 12)), None, usual),
        (Some((1 << 14, 1 << 18)), None, usual),
        (None, Some(1 << 20), usual),
        (None, Some(1 << 12), usual),
        (None, Some(1 << 12), 1),
        (None, Some(1 << 16), u64::MAX),
    ];
    for (threads, (table_bytes, main_table, main_layouts)) in [1, 6, 4, 3, 6, 4, 6, 4].into_iter().zip(tables) {
        let options = LayerOptions { table_bytes, main_table, main_layouts, ..exact(bound, threads) };
        let got = solve(level, reduction, &options).unwrap();
        let what = format!(
            "{what}, bound {bound}, {threads} threads, tables {table_bytes:?} {main_table:?} for {main_layouts} layouts"
        );
        let mut found = got.layers.clone();
        while found.last() == Some(&0) {
            found.pop();
        }

        assert_eq!(found, layers, "{what}");
        match optimum {
            Some(optimum) => {
                assert_replays(level, &got, &what);
                assert_eq!(got.least_moves, optimum, "{what}");
            }
            None => {
                assert_eq!((got.outcome, got.moves), (Outcome::Exhausted, None), "{what}");
                assert_eq!(got.stored, want.len() as u64, "{what}");
            }
        }
    }

    optimum
}

/// Random small rooms against the full-state oracle.
fn fuzz(seed: u64, identical: bool) {
    let (mut solvable, mut unsolvable) = (0, 0);
    for index in 0..700 {
        let Some(room) = micro_fuzzer::generate(seed, index, identical) else { continue };
        let Ok(json) = room.to_json(&format!("fuzz{index}")) else { continue };
        let Ok(level) = Level::build(&json) else { continue };
        let level = Arc::new(level);
        let Ok(start) = Room::new(Arc::clone(&level)) else { continue };
        if start.is_solved() || !start.is_solvable() {
            continue;
        }

        let Ok(graph) = reference_bfs::explore(Arc::clone(&level), 20_000) else { continue };
        let optimum = graph.optimum();
        *(if optimum.is_some() { &mut solvable } else { &mut unsolvable }) += 1;
        finds_the_optimum(&level, optimum, &format!("seed {seed}, room {index}"));
    }

    println!("{solvable} solvable rooms, {unsolvable} unsolvable");
    assert!(solvable > 50 && unsolvable > 100, "{solvable} solvable rooms, {unsolvable} unsolvable");
}

fn limits() {
    let level = common::load("start");
    let known = common::solution("start").len() as i32;
    let reduction = LevelReduction::compute(&level).unwrap();
    // A machine that runs out of memory after a few readings, or has none to begin with.
    let runs_out_after = |good: i64| {
        let readings = AtomicI64::new(0);
        let sampler = move || {
            let free = if readings.fetch_add(1, Ordering::Relaxed) < good { 8 << 30 } else { 1 << 20 };
            MemorySample::new(free, 32 << 30, 40 << 30, 1 << 30, 1 << 30)
        };
        let clock = AtomicI64::new(0);
        let clock = move || clock.fetch_add(MemoryGuard::SAMPLE_INTERVAL, Ordering::Relaxed);
        Some(MemoryGuard::max_with(Box::new(sampler), Box::new(clock)))
    };
    let base = LayerOptions { bound: known, threads: 3, ..LayerOptions::default() };
    for (options, why) in [
        (LayerOptions { max_nodes: 5_000, ..base.clone() }, "node limit reached"),
        (LayerOptions { time_limit: Some(Duration::ZERO), ..base.clone() }, "time limit reached"),
        (LayerOptions { memory: runs_out_after(6), ..base.clone() }, "memory limit reached (free RAM)"),
        (LayerOptions { memory: runs_out_after(0), ..base }, "memory limit reached (free RAM)"),
    ] {
        let r = solve(&level, &reduction, &options).unwrap();
        assert_eq!((r.outcome, r.status.as_str(), r.moves), (Outcome::Stopped, why, None));
        assert!((1..=known).contains(&r.least_moves), "{why}: claims {} moves", r.least_moves);
    }
}

/// The numbers have 56 bits: 32 for the item layouts, the rest for the fish. Only
/// the scripted windoze, with its many fish flags, needs more.
fn numbers_fit() {
    let corpus = ff_testkit::corpus();
    let mut checked = 0;
    for name in corpus.levels_with_solutions().unwrap() {
        let level = common::load(&name);
        let reduction = LevelReduction::verified(&level, Some(&common::solution(&name))).unwrap();
        let fits = StateNumber::new(&level, &reduction.mobile_models, true, 56).is_ok();
        assert_eq!(fits, name != "windoze", "{name}");
        checked += 1;
    }

    assert!(checked > 70, "only {checked} levels");
}
