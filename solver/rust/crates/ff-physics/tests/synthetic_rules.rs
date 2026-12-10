//! Port of `SyntheticRuleTests.cs`: hand-built rooms exercising one rule each.
//! The reference-solution corpus proves the rules compose correctly, but only
//! along paths that work - it never visits a losing state, which is where a
//! search spends most of its time. These pin down the outcomes a search prunes
//! on, in rooms small enough to reason about by hand.

mod common;

use common::{CLOSED_ROOM, ROOM_WITH_EXIT, build, fish_with, item};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "SyntheticRuleTests";

fn main() {
    let tests: [(&str, fn()); 9] = [
        ("UnsupportedItem_FallsToTheFloorAtLoad", unsupported_item_falls_to_the_floor_at_load),
        ("FishPushesLightItem", fish_pushes_light_item),
        ("SmallFishCannotPushHeavyItem", small_fish_cannot_push_heavy_item),
        ("BigFishPushesHeavyItem", big_fish_pushes_heavy_item),
        ("MovingAgainstYourFacing_TurnsInsteadOfMoving", moving_against_your_facing_turns_instead_of_moving),
        ("HeavyItemRestingOnSmallFish_KillsIt", heavy_item_resting_on_small_fish_kills_it),
        ("HeavyItemRestingOnBigFish_IsSurvivable", heavy_item_resting_on_big_fish_is_survivable),
        ("FishAtTheBorder_EscapesWithoutBeingDriven", fish_at_the_border_escapes_without_being_driven),
        ("ItemBlockingTheExit_KeepsTheFishIn", item_blocking_the_exit_keeps_the_fish_in),
    ];
    let trials: Vec<Trial> = tests.into_iter().map(|(name, body)| case(format!("{CLASS}::{name}"), body)).collect();
    run(trials);
}

fn unsupported_item_falls_to_the_floor_at_load() {
    // A room settles before the player gets control, so an item dropped into
    // mid-air by the level file is already resting when play starts.
    let room = build(CLOSED_ROOM, vec![item("item_light", 2, 1)]);

    assert_eq!(4, room.state(1).y, "the item should have fallen to rest on the floor");
    assert!(room.is_fresh(), "the room should be settled after loading");
}

fn fish_pushes_light_item() {
    let mut room = build(CLOSED_ROOM, vec![fish_with("fish_small", 1, 4, false, "goal_no"), item("item_light", 2, 4)]);

    assert!(room.apply_move('r'), "the small fish should be able to push a light item");
    assert_eq!(2, room.state(1).x, "the fish should have advanced");
    assert_eq!(3, room.state(2).x, "the item should have been pushed along");
}

fn small_fish_cannot_push_heavy_item() {
    // Only the big fish has HEAVY power; this is the rule that makes most
    // levels puzzles at all.
    let mut room = build(CLOSED_ROOM, vec![fish_with("fish_small", 1, 4, false, "goal_no"), item("item_heavy", 2, 4)]);

    assert!(!room.apply_move('r'), "the small fish must not move a heavy item");
    assert_eq!(1, room.state(1).x, "a rejected push must not move the fish either");
}

fn big_fish_pushes_heavy_item() {
    let mut room = build(CLOSED_ROOM, vec![fish_with("fish_big", 1, 4, false, "goal_no"), item("item_heavy", 2, 4)]);

    assert!(room.apply_move('R'), "the big fish should be able to push a heavy item");
    assert_eq!(3, room.state(2).x);
}

fn moving_against_your_facing_turns_instead_of_moving() {
    // Turning costs a move symbol of its own but doesn't move the fish -
    // which is why facing has to be part of a search state (solver/docs/001).
    let mut room = build(CLOSED_ROOM, vec![fish_with("fish_small", 3, 4, true, "goal_no")]);

    assert!(room.apply_move('r'), "turning is always possible");
    assert_eq!(3, room.state(1).x, "the first 'r' should only turn the fish around");
    assert!(!room.state(1).is_left);

    assert!(room.apply_move('r'));
    assert_eq!(4, room.state(1).x, "the second 'r' should actually move it");
}

fn heavy_item_resting_on_small_fish_kills_it() {
    // The stress rule: something too heavy for your power resting on you,
    // with nothing else holding it up. This is the main way a solution goes
    // wrong, and the reason is_solvable() is a search's primary prune.
    let room = build(CLOSED_ROOM, vec![fish_with("fish_small", 2, 4, true, "goal_escape"), item("item_heavy", 2, 3)]);

    assert!(!room.state(1).is_alive, "the small fish cannot hold a heavy item");
    assert!(!room.is_solvable(), "a dead fish can never satisfy goal_escape");
    assert!(!room.is_solved());
}

fn heavy_item_resting_on_big_fish_is_survivable() {
    // Same room, stronger fish - confirms the test above is measuring power
    // and not just "a heavy item is nearby".
    let room = build(CLOSED_ROOM, vec![fish_with("fish_big", 2, 4, true, "goal_escape"), item("item_heavy", 2, 3)]);

    assert!(room.state(1).is_alive, "the big fish should hold a heavy item");
    assert!(room.is_solvable());
}

fn fish_at_the_border_escapes_without_being_driven() {
    // Escaping is automatic once a goal_escape model stands at the edge with a
    // clear way out - it costs no move symbol, which is why a solution string
    // ends on the move that gets the fish there, not on the exit.
    let room = build(ROOM_WITH_EXIT, vec![fish_with("fish_small", 0, 3, true, "goal_escape")]);

    assert!(room.state(1).is_out, "the fish should have left the room while it settled");
    assert!(room.is_solved(), "with its only goal satisfied the room is solved");
    assert_eq!(0, room.step_count(), "escaping must not consume a move");
}

fn item_blocking_the_exit_keeps_the_fish_in() {
    let room =
        build(ROOM_WITH_EXIT, vec![fish_with("fish_small", 1, 3, true, "goal_escape"), item("item_fixed", 0, 3)]);

    assert!(!room.state(1).is_out, "the blocked fish should still be in the room");
    assert!(!room.is_solved());
    assert!(room.is_solvable(), "still alive, so the goal is not lost - just not reached");
}
