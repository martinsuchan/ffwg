//! Port of `FishAsObstacleTests.cs`: what happens to a fish that is **in the
//! way** - something lands on it, or something is pushed into it.
//!
//! This decides whether a search has to generate "park here" states at all. If
//! a fish cannot survive being used as a platform or a buffer, parking is only
//! ever about getting out of the way, and the macro expansion can drop a whole
//! class of successors (solver/docs/005).

mod common;

use common::{CLOSED_ROOM, build, fish, fish_with, item, wide};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "FishAsObstacleTests";

fn main() {
    let tests: [(&str, fn()); 6] = [
        ("LightItemFallingOntoSmallFish_KillsIt", light_item_falling_onto_small_fish_kills_it),
        ("LightItemFallingOntoBigFish_KillsItToo", light_item_falling_onto_big_fish_kills_it_too),
        ("ItemRestingOnAFish_IsFine", item_resting_on_a_fish_is_fine),
        ("BigFishCannotPushSmallFish", big_fish_cannot_push_small_fish),
        ("ItemPushedIntoAFish_IsRefused", item_pushed_into_a_fish_is_refused),
        (
            "SecondFishCanTakeOverSupportOfAWideItem_WithoutAFall",
            second_fish_can_take_over_support_of_a_wide_item_without_a_fall,
        ),
    ];
    let trials: Vec<Trial> = tests.into_iter().map(|(name, body)| case(format!("{CLASS}::{name}"), body)).collect();
    run(trials);
}

/// A light item is held up by the big fish, which then swims aside, so the
/// item falls one cell onto the small fish waiting below.
fn light_item_falling_onto_small_fish_kills_it() {
    let mut room = build(
        CLOSED_ROOM,
        vec![
            fish("fish_small", 3, 4), // 1: waiting on the floor
            fish("fish_big", 3, 3),   // 2: holding the item up
            item("item_light", 3, 2), // 3
        ],
    );

    assert!(room.state(1).is_alive, "nothing has happened yet");

    assert!(room.apply_move('L'), "the big fish should swim aside");
    assert_eq!(3, room.state(3).y, "the item should have fallen one cell");
    assert!(!room.state(1).is_alive, "even a LIGHT item kills what it lands on");
}

/// The same fall onto the strongest fish in the game.
fn light_item_falling_onto_big_fish_kills_it_too() {
    let mut room = build(
        CLOSED_ROOM,
        vec![
            fish("fish_big", 3, 4),   // 1: waiting on the floor
            fish("fish_small", 3, 3), // 2: holding the item up
            item("item_light", 3, 2), // 3
        ],
    );

    assert!(room.apply_move('l'), "the small fish should swim aside");
    assert!(!room.state(1).is_alive, "a fall kills regardless of power");
}

/// The contrast that makes the rule clear: the same item, the same fish, but
/// already at rest when play begins. Weight decides that case, not impact.
fn item_resting_on_a_fish_is_fine() {
    let room = build(CLOSED_ROOM, vec![fish("fish_small", 3, 4), item("item_light", 3, 3)]);

    assert!(room.state(1).is_alive, "carrying is not the same as being landed on");
    assert!(room.is_fresh());
}

/// Can one fish shove the other? Both are LIGHT and both have at least LIGHT
/// power, so the weight table alone says yes.
fn big_fish_cannot_push_small_fish() {
    let mut room = build(CLOSED_ROOM, vec![fish_with("fish_big", 1, 4, false, "goal_no"), fish("fish_small", 2, 4)]);

    assert!(!room.apply_move('R'), "a fish is not cargo");
    assert_eq!(1, room.state(1).x);
    assert_eq!(2, room.state(2).x);
}

/// And therefore an item pushed into a waiting fish does not shove it along
/// either - the whole push is simply refused, even with room to spare.
fn item_pushed_into_a_fish_is_refused() {
    let mut room = build(
        CLOSED_ROOM,
        vec![
            fish("fish_small", 4, 4),                      // 1: waiting, room behind it
            fish_with("fish_big", 1, 4, false, "goal_no"), // 2: pusher
            item("item_light", 2, 4),                      // 3
        ],
    );

    assert!(room.apply_move('R'), "push the item one cell");
    assert_eq!(3, room.state(3).x);

    assert!(!room.apply_move('R'), "now the item meets the fish, and stops");
    assert_eq!(3, room.state(3).x, "the item did not advance");
    assert_eq!(4, room.state(1).x, "and the fish was not shoved");
    assert!(room.state(1).is_alive, "a refused push harms nobody");
}

/// The one way a fish can usefully station itself under something: a
/// **multi-cell** item held up by one fish, with the other sliding in under a
/// different part of its footprint. Support changes hands with no fall, so
/// nobody is landed on and nobody dies.
fn second_fish_can_take_over_support_of_a_wide_item_without_a_fall() {
    let mut room = build(
        CLOSED_ROOM,
        vec![
            fish("fish_big", 3, 3),                          // 1: holding it up
            fish_with("fish_small", 1, 3, false, "goal_no"), // 2: coming to relieve it
            wide("item_light", 2, 2, "XXX\n"),               // 3: spans x 2..4
        ],
    );

    assert_eq!(2, room.state(3).y, "the item starts held up");

    assert!(room.apply_move('r'), "the small fish slides under the item's left end");
    assert_eq!(2, room.state(2).x);

    // Downwards, because the small fish is now standing where it came from -
    // and a fish cannot push a fish.
    assert!(room.apply_move('D'), "the big fish drops out from under the item");
    assert_eq!(4, room.state(1).y);
    assert_eq!(2, room.state(3).y, "the item stays up - the small fish now holds it");
    assert!(room.state(1).is_alive);
    assert!(room.state(2).is_alive, "no fall happened, so nobody was crushed");
}
