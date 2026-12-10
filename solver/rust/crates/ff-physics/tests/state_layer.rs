//! Port of `StateLayerTests.cs`: snapshot/restore and the canonical state key -
//! the primitives every search stands on. Two states with the same key are
//! claimed to be interchangeable, and splicing one path segment out for another
//! is only sound if that claim holds, so these check it directly rather than
//! through a search.

mod common;

use std::collections::HashSet;

use common::{corpus_room, key_of, solution};
use ff_physics::Dir;
use ff_testkit::{Trial, case, run};

const CLASS: &str = "StateLayerTests";
const LEVEL: &str = "airplane";

fn main() {
    let tests: [(&str, fn()); 6] = [
        ("RestoreFrom_ReproducesTheStateExactly", restore_from_reproduces_the_state_exactly),
        ("RestoreFrom_RebuildsTheGrid", restore_from_rebuilds_the_grid),
        ("StateKey_DistinguishesEveryStateAlongASolution", state_key_distinguishes_every_state_along_a_solution),
        ("StateKey_IsUnchangedByARejectedMove", state_key_is_unchanged_by_a_rejected_move),
        ("MutableModels_ExcludeTheRoomShape", mutable_models_exclude_the_room_shape),
        ("MutableModels_KeepAnOutputPlug", mutable_models_keep_an_output_plug),
    ];
    let trials: Vec<Trial> = tests.into_iter().map(|(name, body)| case(format!("{CLASS}::{name}"), body)).collect();
    run(trials);
}

fn hex(key: &[u8]) -> String {
    key.iter().map(|b| format!("{b:02X}")).collect()
}

fn restore_from_reproduces_the_state_exactly() {
    let moves: Vec<char> = solution(LEVEL).chars().collect();
    let mut room = corpus_room(LEVEL);
    let half = moves.len() / 2;

    // Somewhere in the middle, where items have been pushed and have fallen.
    for &symbol in &moves[..half] {
        assert!(room.apply_move(symbol));
    }

    let mid = room.capture();
    let mid_key = key_of(&room);

    // Wander off, then come back.
    for &symbol in &moves[half..half + 20] {
        room.apply_move(symbol);
    }

    room.restore_from(&mid);
    assert_eq!(mid_key, key_of(&room), "restoring did not reproduce the state key");

    // The real test of a restore is that the future still works: the rest of
    // the solution must replay from here and still solve the level.
    for (i, &symbol) in moves.iter().enumerate().skip(half) {
        assert!(room.apply_move(symbol), "move {i} failed after a restore");
    }

    assert!(room.is_solved(), "the level should still solve after restoring mid-solution");
}

fn restore_from_rebuilds_the_grid() {
    // The grid is derived, not stored in a snapshot, so a restore has to
    // re-stamp it - otherwise moves would pass through stale occupancy.
    let moves: Vec<char> = solution(LEVEL).chars().collect();
    let mut room = corpus_room(LEVEL);
    let start = room.capture();

    for &symbol in &moves[..60] {
        room.apply_move(symbol);
    }

    room.restore_from(&start);

    let fresh = corpus_room(LEVEL);
    for y in 0..fresh.level().height {
        for x in 0..fresh.level().width {
            assert_eq!(fresh.get_model(x, y), room.get_model(x, y), "grid differs at ({x},{y})");
        }
    }
}

fn state_key_distinguishes_every_state_along_a_solution() {
    // Also re-establishes the docs/003 finding at test time: a reference
    // solution never revisits a state, so all 236 keys must be distinct. A key
    // too coarse to tell two real states apart would show up here.
    let moves = solution(LEVEL);
    let mut room = corpus_room(LEVEL);

    let mut seen: HashSet<String> = HashSet::from([hex(&key_of(&room))]);
    for symbol in moves.chars() {
        assert!(room.apply_move(symbol));
        assert!(seen.insert(hex(&key_of(&room))), "two different states along the solution produced the same key");
    }

    assert_eq!(moves.chars().count() + 1, seen.len());
}

fn state_key_is_unchanged_by_a_rejected_move() {
    // The documented caveat, pinned down: set_touched() writes touch_dir even
    // when a move is refused, so the key must not include it. If it did, merely
    // probing a successor would change the key of the state you are standing
    // in - and a search would never find its way back.
    let mut room = corpus_room(LEVEL);
    let before = key_of(&room);

    assert!(!room.apply_move('?'), "expected an unknown symbol to be refused");
    assert_eq!(before, key_of(&room), "an unknown symbol changed the state key");

    // Now the case that actually records touch_dir: a legal symbol whose move
    // is blocked. Swim down until the hull refuses, comparing across the
    // refusal itself.
    let mut applied = 0;
    loop {
        let before_move = key_of(&room);
        if !room.apply_move('d') {
            assert_eq!(before_move, key_of(&room), "a blocked move changed the state key");
            break;
        }

        applied += 1;
        assert!(applied < 50, "expected the fish to be blocked swimming down");
    }

    assert!(applied > 0);
}

fn mutable_models_exclude_the_room_shape() {
    // Model 0 is the room's wall shape in every level: not alive, FIXED, no
    // goal - so it can never change and has no business in a state key.
    let level = ff_testkit::corpus().load_level(LEVEL).unwrap();

    assert!(!level.mutable_models.contains(&0), "the room shape should not be in the state key");
    assert_eq!(level.model_count() - 1, level.mutable_models.len());
}

fn mutable_models_keep_an_output_plug() {
    // windoze's spuntik starts FIXED but turns into a normal LIGHT item as fish
    // go out through it, so "FIXED means immovable" is not enough on its own to
    // drop a model from the key.
    let level = ff_testkit::corpus().load_level("windoze").unwrap();

    // C# Array.FindIndex over Level.Models (border included, -1 when absent).
    let plug = level.models.iter().position(|m| m.out_dir != Dir::No).map_or(-1, |i| i as i32);
    assert!(plug > -1, "windoze should declare an output_* plug");
    assert!(level.mutable_models.contains(&(plug as usize)), "the output plug must be in the state key");
}
