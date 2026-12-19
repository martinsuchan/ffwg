//! Port of `Micro/StuckDetectionTests.cs`: the stuck-item rule (on by default
//! since docs/020) earns its keep - on the levels built around a permanent
//! wedge it must cut the search, and it must never change the answer.
//! Soundness on every reachable state is `MicroTests::Stuck_NeverCondemnsASolvableState`.
//!
//! C# reaches the solver's private `_room`, `_key`, `_mobile` and `NoWayOut`
//! by reflection; here the `#[doc(hidden)]` hooks (`room_mut`, `write_key`,
//! `no_way_out`).

mod common;

use std::sync::Arc;

use common::micro_checks;
use common::reference_bfs;
use ff_physics::Room;
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{SolveOptions, Solver};
use ff_search::stuck_detector::{CACHE_BYTE_LIMIT, StuckDetector};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "StuckDetectionTests";

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for name in ["drop-trap-well", "two-fish-wedge", "goal-out-wedge"] {
        trials
            .push(case(format!("{CLASS}::Stuck_PrunesTheDeadSubtree::{name}"), move || prunes_the_dead_subtree(name)));
    }

    trials.push(case(format!("{CLASS}::StuckDistances_CutTheDetour"), cut_the_detour));
    trials.push(case(format!("{CLASS}::Stuck_GoalOutItemWedgedForGood_IsDead"), goal_out_item_wedged));
    trials.push(case(format!("{CLASS}::Stuck_VerdictIndependentOfQueryOrder"), verdict_independent_of_order));
    for level in ff_testkit::micro_levels() {
        let name = level.name.clone();
        trials.push(case(format!("{CLASS}::Stuck_DetectorMatchesDirectAnalysis::{name}"), move || {
            let violations =
                micro_checks::stuck_detector_agrees(&reference_bfs::for_level(ff_testkit::micro_level(&name)));
            assert!(
                violations.is_empty(),
                "{name}: {} states disagree, e.g. {}",
                violations.len(),
                violations.first().map_or("", |v| v.message.as_str())
            );
        }));
    }

    trials.push(case(format!("{CLASS}::Stuck_CacheLimitChangesNoVerdict"), cache_limit));
    trials.push(case(format!("{CLASS}::Stuck_ProbationSwitchesOffOnlyAUselessRule"), probation));
    run(trials);
}

fn length(moves: &Option<String>) -> Option<usize> {
    moves.as_ref().map(|m| m.encode_utf16().count())
}

/// Levels whose dead subtree sits below the optimum, so plain A* has to search it.
fn prunes_the_dead_subtree(name: &str) {
    let micro = ff_testkit::micro_level(name);
    let with = common::result(micro, common::variant("astar"));
    let without = common::result(micro, common::variant("astar-nostuck"));

    assert_eq!(micro.expect.map(|e| e as usize), length(&with.moves), "{name}: answer with the rule");
    assert_eq!(length(&without.moves), length(&with.moves), "{name}: the rule changed the answer");
    assert!(with.optimal, "{name}: no longer flagged optimal");
    assert!(with.expanded < without.expanded, "{name}: expansions {} -> {}", without.expanded, with.expanded);
    assert!(
        with.states_stored < without.states_stored,
        "{name}: stored {} -> {}",
        without.states_stored,
        with.states_stored
    );
}

/// The stuck-wall distances (docs/021) on their own: in detour-wedge no state
/// is dead, so only the raised estimate lifts the dear states above the optimum.
fn cut_the_detour() {
    let micro = ff_testkit::micro_level("detour-wedge");
    let with = common::result(micro, common::variant("astar"));
    let dead_ends_only = common::result(micro, common::variant("astar-nodist"));
    let without = common::result(micro, common::variant("astar-nostuck"));

    assert_eq!(micro.expect.map(|e| e as usize), length(&with.moves));
    assert_eq!(
        without.expanded, dead_ends_only.expanded,
        "setup: nothing here is dead, the dead-end half should not change the search"
    );
    assert!(with.expanded < dead_ends_only.expanded, "expansions {} -> {}", dead_ends_only.expanded, with.expanded);
}

/// The goal_out half of the rule, on its own: three moves left drop the item
/// into the pocket, and from then on it can never leave.
fn goal_out_item_wedged() {
    let level = Arc::new(ff_testkit::micro_level("goal-out-wedge").build());

    assert!(!no_way_out(&mut Solver::new(&level, None).unwrap(), ""), "the start is solvable");
    assert!(
        !no_way_out(&mut Solver::new(&level, None).unwrap(), "ll"),
        "one step short of the pocket the item can still be pushed out"
    );
    let mut solver = Solver::new(&level, None).unwrap();
    assert!(no_way_out(&mut solver, "lll"), "item wedged in the pocket: {}", micro_checks::describe(solver.room()));
}

/// Verdicts are shared through one cache, so a verdict must not depend on
/// which probe asked first - the same layouts asked in the opposite order on
/// a second solver.
fn verdict_independent_of_order() {
    let level = Arc::new(ff_testkit::micro_level("two-fish-wedge").build());
    let histories = ["", "d", "dr", "dd", "ddr", "DDDDD", "drDDDDD", "DDDDDdr"];

    let mut forward = Solver::new(&level, None).unwrap();
    let expected: Vec<bool> = histories.iter().map(|h| no_way_out(&mut forward, h)).collect();
    assert!(expected.iter().any(|&v| v), "setup: some history should wedge the post");
    assert!(expected.iter().any(|&v| !v), "setup: some history should stay solvable");

    let mut backward = Solver::new(&level, None).unwrap();
    for i in (0..histories.len()).rev() {
        assert_eq!(expected[i], no_way_out(&mut backward, histories[i]), "after '{}'", histories[i]);
    }
}

/// Probation: a rule that has discarded nothing by the deadline is switched
/// off and the search goes on exactly as without it; one that has discarded
/// something stays on.
fn probation() {
    // start has no dead ends at all: off after 1,000 expansions.
    let start = common::load("start");
    let mut useless = Solver::new(&start, None).unwrap();
    let probed =
        useless.solve(&SolveOptions { max_nodes: 3_000_000, stuck_probation: 1_000, ..SolveOptions::default() });
    let off = Solver::new(&start, None).unwrap().solve(&SolveOptions {
        max_nodes: 3_000_000,
        detect_stuck: false,
        ..SolveOptions::default()
    });
    assert!(!useless.stuck_active(), "start: the rule should have been switched off");
    assert_eq!(0, useless.stuck_pruned());
    assert_eq!(off.moves, probed.moves);
    assert_eq!(off.expanded, probed.expanded);
    assert_eq!(off.states_stored, probed.states_stored);

    // wc is mostly dead ends, the first of them at expansion 1,537: the rule
    // proves itself within its probation and stays on.
    let wc = common::load("wc");
    let mut useful = Solver::new(&wc, None).unwrap();
    let kept = useful.solve(&SolveOptions { max_nodes: 3_000_000, stuck_probation: 5_000, ..SolveOptions::default() });
    assert!(useful.stuck_active(), "wc: the rule should have stayed on");
    assert!(useful.stuck_pruned() > 0, "wc: pruned {}", useful.stuck_pruned());
    assert!(useful.stuck_first_prune_at() <= 5_000, "wc: first prune at {}", useful.stuck_first_prune_at());
    assert_eq!(Some(100), length(&kept.moves));
}

/// A cache too small for a single verdict gives the same ones as a large one, only each
/// is worked out every time. Rust only: the layer search sets the limit by the free memory.
fn cache_limit() {
    let level = Arc::new(ff_testkit::micro_level("two-fish-wedge").build());
    let reduction = LevelReduction::compute(&level).unwrap();
    let histories = ["", "d", "dr", "dd", "ddr", "DDDDD", "drDDDDD", "DDDDDdr"];
    let ask = |limit: i64| {
        let detector = StuckDetector::new(&level, &reduction, &reduction.mobile_models).unwrap();
        detector.set_cache_limit(limit);
        let mut dead = Vec::new();
        for moves in histories.iter().chain(&histories) {
            let mut room = Room::new(Arc::clone(&level)).unwrap();
            assert!(moves.chars().all(|m| room.apply_move(m)), "setup: '{moves}' is not possible");
            let mut key = vec![0; reduction.state_key_size()];
            room.write_state_key_for(&mut key, &reduction.mobile_models);
            dead.push(detector.no_way_out(&room, &key, &mut detector.new_probe()));
            detector.trim_if_full();
            assert!(!detector.is_full(), "limit {limit}: still full after a trim");
        }

        (dead, detector.analyses(), detector.cached_bytes())
    };

    let (dead, analyses, kept) = ask(CACHE_BYTE_LIMIT);
    assert!(dead.contains(&true) && dead.contains(&false), "setup: {dead:?}");
    assert!(analyses <= histories.len() as i64 && kept > 0, "{analyses} analyses, {kept} bytes");
    // Room for one entry, as entries are counted too, and for no distance map.
    let (same, more, left) = ask(CACHE_BYTE_LIMIT >> 18);
    assert_eq!(same, dead);
    assert!(more > analyses && left == 0, "{more} analyses, {left} bytes left");
}

/// Puts the solver's room into the state after `moves` and asks its NoWayOut.
fn no_way_out(solver: &mut Solver, moves: &str) -> bool {
    let room = solver.room_mut();
    room.reset();
    for m in moves.chars() {
        assert!(room.apply_move(m), "setup: '{m}' in '{moves}' is not possible");
    }

    solver.write_key();
    solver.no_way_out()
}
