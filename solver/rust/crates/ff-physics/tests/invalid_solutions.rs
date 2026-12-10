//! Port of `InvalidSolutionTests.cs`: the other half of the correctness
//! argument. A validator that accepts every real solution is worthless if it
//! also accepts wrong ones. These pin down the three distinct ways a candidate
//! move string can be bad, and - importantly - that each is reported at the
//! right place.
//!
//! A solver's search leans on exactly this: `Room::apply_move` returning false
//! is how an illegal successor gets discarded, and `Room::is_solved` is the
//! goal test. Both being strict is what stops a search "solving" a level it
//! hasn't.

mod common;

use common::{corpus_room, solution};
use ff_physics::{Room, SolutionValidator};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "InvalidSolutionTests";
const LEVEL: &str = "airplane";

fn main() {
    let tests: [(&str, fn()); 7] = [
        ("UnknownSymbol_IsRejectedAtItsIndex", unknown_symbol_is_rejected_at_its_index),
        ("BlockedMove_IsRejected", blocked_move_is_rejected),
        ("MoveAfterTheFishHasEscaped_IsRejected", move_after_the_fish_has_escaped_is_rejected),
        ("EmptySolution_IsNotSolved", empty_solution_is_not_solved),
        ("TruncatedSolution_AppliesCleanlyButIsNotSolved", truncated_solution_applies_cleanly_but_is_not_solved),
        ("UnknownSymbol_LeavesTheRoomUntouched", unknown_symbol_leaves_the_room_untouched),
        ("BlockedMove_LeavesTheRoomUntouched", blocked_move_leaves_the_room_untouched),
    ];
    let mut trials: Vec<Trial> = tests.into_iter().map(|(name, body)| case(format!("{CLASS}::{name}"), body)).collect();

    for level in ["airplane", "gems", "cannons", "start"] {
        trials.push(case(format!("{CLASS}::SolutionIsNotSolvedBeforeItsLastMove::{level}"), move || {
            solution_is_not_solved_before_its_last_move(level)
        }));
    }

    run(trials);
}

// -------------------------------------------------- rejected move strings --

fn unknown_symbol_is_rejected_at_its_index() {
    let result = SolutionValidator::validate(&mut corpus_room(LEVEL), "uuX");

    assert!(!result.solved);
    assert!(result.error.is_some());
    assert_eq!(2, result.steps, "should stop at the bad symbol, having applied the two before it");
    assert_eq!('X', result.failed_symbol);
}

fn blocked_move_is_rejected() {
    // airplane's small fish starts just above the hull: it can swim down a few
    // cells and is then blocked. Driving it into that wall must fail rather
    // than quietly doing nothing.
    let result = SolutionValidator::validate(&mut corpus_room(LEVEL), &"d".repeat(40));

    assert!(!result.solved);
    assert!(result.error.is_some());
    assert!(result.steps > 0 && result.steps < 40, "expected to be blocked partway, stopped at {}", result.steps);
    assert_eq!('d', result.failed_symbol);
}

fn move_after_the_fish_has_escaped_is_rejected() {
    // Every move symbol belongs to a specific fish, and a fish that has left
    // the room can't be driven (Unit::willMove()), so a solution with anything
    // appended to it must be rejected, not silently ignored.
    let solved = solution(LEVEL);
    let result = SolutionValidator::validate(&mut corpus_room(LEVEL), &format!("{solved}u"));

    assert!(!result.solved);
    assert!(result.error.is_some());
    assert_eq!(solved.chars().count() as i32, result.steps, "the real solution should apply in full first");
}

// ------------------------------------------- valid moves, but not a win --

fn empty_solution_is_not_solved() {
    let result = SolutionValidator::validate(&mut corpus_room(LEVEL), "");

    assert!(!result.solved);
    assert!(result.error.is_none(), "an empty string is not an error, it just doesn't solve anything");
    assert_eq!(0, result.steps);
}

fn truncated_solution_applies_cleanly_but_is_not_solved() {
    let solved = solution(LEVEL);
    let truncated = &solved[..solved.len() - 1];

    let result = SolutionValidator::validate(&mut corpus_room(LEVEL), truncated);

    assert!(result.error.is_none(), "every move of a prefix is still legal");
    assert_eq!(truncated.chars().count() as i32, result.steps);
    assert!(!result.solved, "one move short of the end must not count as solved");
}

/// The strongest form of the above: a level must be solved on the last move
/// and no earlier. Catches an is_solved() that fires too eagerly - which would
/// make a search return truncated "solutions".
fn solution_is_not_solved_before_its_last_move(level: &str) {
    let moves: Vec<char> = solution(level).chars().collect();
    let mut room = corpus_room(level);

    assert!(!room.is_solved(), "{level} is solved before any move was made");

    for (i, &symbol) in moves.iter().enumerate() {
        assert!(room.apply_move(symbol), "{level}: move {i} ('{symbol}') was rejected");

        let last = i == moves.len() - 1;
        if last {
            assert_eq!(last, room.is_solved(), "{level}: not solved after the final move");
        } else {
            assert_eq!(last, room.is_solved(), "{level}: reported solved after move {i} of {}", moves.len());
        }
    }
}

// ------------------------------------------------- rejection is harmless --

/// An unknown symbol must leave the room exactly as it was, at every point
/// along a real solution - otherwise a search would corrupt its own state just
/// by probing a successor that turns out to be illegal.
fn unknown_symbol_leaves_the_room_untouched() {
    let moves: Vec<char> = solution(LEVEL).chars().collect();
    let mut room = corpus_room(LEVEL);

    for (i, &symbol) in moves.iter().enumerate() {
        let before = snapshot(&room);
        assert!(!room.apply_move('?'), "'?' was accepted as a move at step {i}");
        assert_unchanged(&before, &room, &format!("after a rejected '?' at step {i}"));

        assert!(room.apply_move(symbol), "move {i} ('{symbol}') was rejected");
    }

    assert!(room.is_solved(), "probing rejected moves broke the solution");
}

/// The same for a *legal symbol whose move is impossible* - the case a search
/// hits constantly. Swims the small fish down until the hull blocks it, then
/// checks that the failed attempt changed nothing and the fish still moves.
fn blocked_move_leaves_the_room_untouched() {
    let mut room = corpus_room(LEVEL);

    let mut applied = 0;
    loop {
        let before = snapshot(&room);
        if !room.apply_move('d') {
            assert_unchanged(&before, &room, "after a blocked 'd'");
            break;
        }

        applied += 1;
        assert!(applied < 50, "expected the small fish to be blocked swimming down");
    }

    assert!(applied > 0, "the small fish should manage at least one downward move");
    assert!(room.apply_move('u'), "the fish should still be drivable after a blocked move");
}

// ---------------------------------------------------------------- helpers --

/// Everything a rejected move must not touch. touch_dir is deliberately
/// excluded: set_touched() records it even on a rejected move, which is why
/// solver/docs/001 requires a search to keep it out of its state key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ModelSnapshot {
    x: i16,
    y: i16,
    is_left: bool,
    is_alive: bool,
    is_lost: bool,
    is_out: bool,
}

fn model_snapshot(room: &Room, i: usize) -> ModelSnapshot {
    let m = room.state(i);
    ModelSnapshot { x: m.x, y: m.y, is_left: m.is_left, is_alive: m.is_alive, is_lost: m.is_lost, is_out: m.is_out }
}

fn snapshot(room: &Room) -> Vec<ModelSnapshot> {
    (0..room.model_count()).map(|i| model_snapshot(room, i)).collect()
}

fn assert_unchanged(before: &[ModelSnapshot], room: &Room, context: &str) {
    for (i, expected) in before.iter().enumerate() {
        assert_eq!(*expected, model_snapshot(room, i), "model {i} changed {context}");
    }

    assert!(room.is_fresh(), "the room is not settled {context}");
}
