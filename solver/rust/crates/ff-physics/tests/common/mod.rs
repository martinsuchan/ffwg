//! Helpers shared by the ported physics test files: the hand-built rooms of
//! `SyntheticRuleTests.cs` / `FishAsObstacleTests.cs` (each C# file carries its
//! own identical copy) and `TestCorpus.cs`'s `Room` / `Solution`. Each test
//! binary uses a subset, hence the `dead_code` allow.

#![allow(dead_code)]

use std::sync::Arc;

use ff_physics::{Level, LevelJson, ModelJson, Room};

/// A 7x6 room, walled all round, with a 5x4 interior (x 1..5, y 1..4) and a
/// floor at y = 5. (C# raw string literal: no trailing newline.)
pub const CLOSED_ROOM: &str = "XXXXXXX\nX.....X\nX.....X\nX.....X\nX.....X\nXXXXXXX";

/// The same room with a gap in the left wall at y = 3.
pub const ROOM_WITH_EXIT: &str = "XXXXXXX\nX.....X\nX.....X\n......X\nX.....X\nXXXXXXX";

pub fn fish(kind: &str, x: i32, y: i32) -> ModelJson {
    fish_with(kind, x, y, true, "goal_no")
}

pub fn fish_with(kind: &str, x: i32, y: i32, is_left: bool, goal: &str) -> ModelJson {
    ModelJson { kind: kind.into(), x, y, shape: "X\n".into(), goal: goal.into(), is_left }
}

pub fn item(kind: &str, x: i32, y: i32) -> ModelJson {
    wide(kind, x, y, "X\n")
}

pub fn wide(kind: &str, x: i32, y: i32, shape: &str) -> ModelJson {
    ModelJson { kind: kind.into(), x, y, shape: shape.into(), goal: "goal_no".into(), is_left: true }
}

/// Builds a room from a wall shape plus models. The wall is always model 0,
/// matching how every real level declares it, so the models passed here start
/// at index 1.
pub fn build(walls: &str, models: Vec<ModelJson>) -> Room {
    let rows: Vec<&str> = walls.split('\n').collect();
    let mut all = vec![ModelJson {
        kind: "item_fixed".into(),
        x: 0,
        y: 0,
        shape: format!("{walls}\n"),
        goal: "goal_no".into(),
        is_left: true,
    }];
    all.extend(models);
    let level = LevelJson {
        name: "synthetic".into(),
        width: rows.iter().map(|r| r.len() as i32).max().unwrap(),
        height: rows.len() as i32,
        models: all,
        source_level: None,
    };
    Room::new(Arc::new(Level::build(&level).unwrap())).unwrap()
}

/// A fresh, settled room for a corpus level (C# `TestCorpus.Room`).
pub fn corpus_room(level: &str) -> Room {
    Room::new(Arc::new(ff_testkit::corpus().load_level(level).unwrap())).unwrap()
}

/// The archive's original solution, from legacy/solution/old/ where a shorter
/// one replaced it (C# `TestCorpus.Solution`).
pub fn solution(level: &str) -> String {
    ff_testkit::corpus()
        .try_read_original_solution(level)
        .unwrap_or_else(|| panic!("no reference solution for {level}"))
}

/// The room's canonical state key (C# `KeyOf`).
pub fn key_of(room: &Room) -> Vec<u8> {
    let mut key = vec![0u8; room.state_key_size()];
    room.write_state_key(&mut key);
    key
}
