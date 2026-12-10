//! Port of `Micro/WhiteBoxTests.cs`: checks on solver internals that no
//! end-to-end run reliably reaches. C# uses reflection on private members;
//! here the solver's `#[doc(hidden)]` hooks and `LevelReduction::with_frozen`.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use ff_physics::Level;
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{SolveOptions, Solver};
use ff_testkit::{case, run};

const CLASS: &str = "WhiteBoxTests";

fn main() {
    run(vec![
        case(format!("{CLASS}::StuckCache_VerdictDoesNotDependOnHistory_C1"), verdict_does_not_depend_on_history),
        case(format!("{CLASS}::WrongReduction_FailsLoudly_C6"), wrong_reduction_fails_loudly),
    ]);
}

/// C1: the stuck verdict cache must be keyed on the fish flags too: in
/// heavy-gate the same layout is hopeless once the big fish has left and fine
/// while it is still there.
fn verdict_does_not_depend_on_history() {
    let level = Arc::new(ff_testkit::micro_level("heavy-gate").build());

    // The big fish swims up and out, leaving the plug where it is.
    const BIG_FISH_LEAVES: &str = "UURRRR";

    let fresh = no_way_out(&mut Solver::new(&level, None).unwrap(), &level, "");
    assert!(!fresh, "setup: at the start the big fish can still free the small one");

    let mut solver = Solver::new(&level, None).unwrap();
    let after_exit = no_way_out(&mut solver, &level, BIG_FISH_LEAVES);
    assert!(after_exit, "setup: with the big fish gone the small fish is walled in for good");

    let cached = no_way_out(&mut solver, &level, "");
    assert_eq!(
        fresh, cached,
        "the start position was condemned because a same-layout state without the big fish was evaluated first"
    );
}

/// C6: a model the reduction froze must never move unnoticed - the search has
/// to stop with an error (C# `InvalidOperationException`, Rust a panic with
/// the same message).
fn wrong_reduction_fails_loudly() {
    let level = Arc::new(ff_testkit::micro_level("perf-crossing").build());
    let items: Vec<usize> = (0..level.model_count()).filter(|&i| level.models[i].kind == "item_light").collect();
    assert_eq!(1, items.len(), "one light item");
    let mut solver = Solver::new(&level, Some(LevelReduction::with_frozen(&level, &items).unwrap())).unwrap();

    let error = catch_unwind(AssertUnwindSafe(|| {
        solver.solve(&SolveOptions { max_nodes: 100_000, ..SolveOptions::default() })
    }))
    .expect_err("the search should fail");
    let message = error
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| error.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default();
    assert!(message.contains("proven immobile"), "message: {message}");
}

/// Puts the solver's room into the state after `moves` and asks NoWayOut.
fn no_way_out(solver: &mut Solver, level: &Level, moves: &str) -> bool {
    let room = solver.room_mut();
    room.reset();
    for m in moves.chars() {
        assert!(room.apply_move(m), "setup: '{m}' in '{moves}' is not possible");
    }

    if !moves.is_empty() {
        let big: Vec<usize> =
            level.units.iter().map(|u| u.model).filter(|&m| level.models[m].kind == "fish_big").collect();
        assert_eq!(1, big.len(), "one big fish");
        assert!(room.state(big[0]).is_out, "setup: the big fish should be out");
    }

    solver.write_key();
    solver.no_way_out()
}
