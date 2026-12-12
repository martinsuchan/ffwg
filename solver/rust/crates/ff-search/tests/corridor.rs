//! Corridor search (solver/docs/044): `Corridor::build` on every level with a
//! solution, at margin 0 (the tightest corridor, so it checks that the round
//! observer sees every cell: load-time settles, falls) and margin 1 (the
//! default). The build replays the solution on the corridor and on the level
//! and fails unless both agree after every move; that guard is the check here.
//! Plus a micro level whose item starts in mid-water and falls three cells at
//! load, which a per-move trace would never show.
//!
//! `structure` checks, on every level and margin, what makes the corridor a
//! pure restriction of the level: every kept cell that is not solid has a kept
//! or solid cell (or the grid's edge) directly below it, every frozen item
//! rests on something solid, and every movable model's cells are kept. Solid =
//! immovable models of the level plus frozen items. A micro level checks that
//! an unmoved item resting on a moving one is not frozen.

use std::sync::Arc;

use ff_physics::{Level, LevelLoader, LvlFormat, Room, SolutionValidator};
use ff_search::corridor::{Corridor, verify_replay};
use ff_search::solver::{SolveOptions, Solver};
use ff_testkit::{Trial, case, corpus, run};

const MARGINS: [i32; 2] = [0, 1];

fn main() {
    let c = corpus();
    let mut names: Vec<String> =
        c.level_names().unwrap().iter().filter(|n| c.try_read_solution(n).is_some()).cloned().collect();
    names.sort();

    let mut trials: Vec<Trial> = Vec::new();
    let count = names.len();
    trials.push(case("Corridor::covers_every_solution", move || {
        assert_eq!(count, 81, "levels with a solution in legacy/solution");
    }));

    for name in names {
        for margin in MARGINS {
            let name = name.clone();
            let n = name.clone();
            trials.push(case(format!("Corridor::guard::margin{margin}::{name}"), move || guard(&n, margin)));
            trials.push(case(format!("Corridor::structure::margin{margin}::{name}"), move || structure(&name, margin)));
        }
    }

    trials.push(case("Corridor::sees_the_load_time_fall", sees_the_load_time_fall));
    trials.push(case("Corridor::rejects_a_negative_margin", rejects_a_negative_margin));
    trials.push(case("Corridor::item_on_a_moving_item_is_not_frozen", item_on_a_moving_item_is_not_frozen));
    run(trials);
}

/// The corridor builds (its guard passes), keeps every visited cell, freezes
/// only unmoved items, keeps the model indices, and its JSON round-trips.
fn guard(name: &str, margin: i32) {
    let c = corpus();
    let json = LevelLoader::load_file(c.level_path(name)).unwrap();
    let level = Arc::new(Level::build(&json).unwrap());
    let moves = c.try_read_solution(name).unwrap();
    let corridor = Corridor::build(&json, &level, &moves, margin).unwrap_or_else(|e| panic!("{e}"));

    for (i, &v) in corridor.visited.iter().enumerate() {
        assert!(!v || corridor.region[i], "{name}: visited cell {i} outside the region");
    }

    assert_eq!(corridor.json.name, format!("{name}-corridor"));
    assert_eq!(corridor.json.source_level.as_deref(), Some(name));
    let extra = usize::from(corridor.wall_cells > 0);
    assert_eq!(corridor.json.models.len(), json.models.len() + extra);
    assert!(corridor.kept_water_cells <= corridor.water_cells);
    assert!(corridor.moved_items <= corridor.items);
    for &m in &corridor.frozen {
        assert_eq!(corridor.json.models[m].kind, "item_fixed");
    }

    // What --corridor-json writes is the same level.
    let reread = LevelLoader::parse(&LevelLoader::to_json(&corridor.json)).unwrap();
    assert_eq!(reread, corridor.json);
    verify_replay(&level, &Arc::new(Level::build(&reread).unwrap()), &moves).unwrap();
}

/// The corridor of a corpus level and its solution.
fn corridor_of(name: &str, margin: i32) -> (Arc<Level>, Corridor) {
    let c = corpus();
    let json = LevelLoader::load_file(c.level_path(name)).unwrap();
    let level = Arc::new(Level::build(&json).unwrap());
    let moves = c.try_read_solution(name).unwrap();
    let corridor = Corridor::build(&json, &level, &moves, margin).unwrap_or_else(|e| panic!("{e}"));
    (level, corridor)
}

fn structure(name: &str, margin: i32) {
    let (level, corridor) = corridor_of(name, margin);
    check_structure(name, &level, &corridor);
}

/// The invariants that make the corridor a restriction of `level` (see the
/// module docs), computed independently of `Corridor::build`.
fn check_structure(name: &str, level: &Level, corridor: &Corridor) {
    let (w, h) = (level.width, level.height);
    let at = |x: i32, y: i32| (y * w + x) as usize;
    let inside = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h;
    let cells_of = |m: usize| -> Vec<(i32, i32)> {
        let def = &level.models[m];
        (0..def.shape.mark_count())
            .map(|j| (def.x as i32 + def.shape.mark_x[j] as i32, def.y as i32 + def.shape.mark_y[j] as i32))
            .collect()
    };

    let frozen = |m: usize| corridor.frozen.contains(&m);
    let mut solid = vec![false; (w * h) as usize];
    let mut occupied = vec![false; (w * h) as usize];
    for m in 0..level.model_count() {
        let immovable = !level.mutable_models.contains(&m);
        for (x, y) in cells_of(m) {
            if inside(x, y) {
                occupied[at(x, y)] = true;
                solid[at(x, y)] |= immovable || frozen(m);
            }
        }
    }

    // Downward closure.
    for y in 0..h {
        for x in 0..w {
            let i = at(x, y);
            if !corridor.kept[i] || solid[i] || y + 1 >= h {
                continue;
            }

            let below = at(x, y + 1);
            assert!(
                corridor.kept[below] || solid[below],
                "{name}: kept cell ({x},{y}) has a cell below that is neither kept nor solid"
            );
        }
    }

    // Frozen items rest on something solid (not themselves), or on the bottom edge.
    for &m in &corridor.frozen {
        let own = cells_of(m);
        let supported = own.iter().any(|&(x, y)| {
            !own.contains(&(x, y + 1)) && inside(x, y) && (y + 1 >= h || (y + 1 >= 0 && solid[at(x, y + 1)]))
        });
        assert!(supported, "{name}: frozen model {m} ({}) is not supported", level.models[m].kind);
        assert!(!own.iter().any(|&(x, y)| inside(x, y) && corridor.kept[at(x, y)]), "{name}: frozen {m} is kept");
    }

    // Every still-movable model's cells are kept.
    for &m in level.mutable_models.iter().filter(|&&m| !frozen(m)) {
        for (x, y) in cells_of(m) {
            assert!(!inside(x, y) || corridor.kept[at(x, y)], "{name}: model {m}'s cell ({x},{y}) is not kept");
        }
    }

    // The new wall is exactly the free cells outside `kept`.
    let walls = (0..w * h).filter(|&i| !corridor.kept[i as usize] && !occupied[i as usize]).count();
    assert_eq!(walls, corridor.wall_cells, "{name}: new wall cells");
}

const FALL: &str = "\
# s: fish_small >
# a: item_light
XXXXXXXXX
X...a...X
X.......X
X.......X
X.......X
XXXXX...X
Xs.......
XXXXXXXXX
";

/// The item `a` starts at (4,1) in mid-water and falls through (4,2) and
/// (4,3) to (4,4) while the level loads; the fish never goes near. With
/// margin 0 the corridor must still hold the item's start cell and its whole
/// fall column (seen only in the rounds of the load-time settle).
fn sees_the_load_time_fall() {
    let lvl = LvlFormat::parse("fall", FALL).unwrap();
    let level = Arc::new(Level::build(&lvl.json).unwrap());
    let options = SolveOptions { threads: 1, memory: None, ..SolveOptions::default() };
    let moves = Solver::new(&level, None).unwrap().solve(&options).moves.expect("the micro level is solvable");

    let corridor = Corridor::build(&lvl.json, &level, &moves, 0).unwrap_or_else(|e| panic!("{e}"));
    for y in 1..=4 {
        assert!(corridor.was_visited(4, y), "(4,{y}) of the fall column was not seen");
        assert!(corridor.contains(4, y), "(4,{y}) of the fall column is outside the region");
    }

    // Beside the column nothing moved: walled off at margin 0.
    assert!(!corridor.contains(3, 2) && !corridor.contains(5, 2));
    assert_eq!((corridor.items, corridor.moved_items), (1, 1));
    assert!(corridor.wall_cells > 0);
}

const STACK: &str = "\
# s: fish_small
# d: item_light
# c: item_light
# a: item_light
# b: item_light
XXXXXXXXXXXXX
X...........X
Xd....b.....X
Xc...aaa.s...
XXXXXXXXXXXXX
";

/// `b` rests on `a`, which the fish pushes one cell left (`b` stays put, still
/// on `a`). At margin 0 `b` lies outside the region and never moves, but it
/// rests on a movable item, so it stays a normal item and its cell and the
/// column below stay open. `c` rests on the floor and `d` on `c` (declared
/// first, so freezing needs the fixed point): both are frozen.
fn item_on_a_moving_item_is_not_frozen() {
    let lvl = LvlFormat::parse("stack", STACK).unwrap();
    let level = Arc::new(Level::build(&lvl.json).unwrap());
    let (d, c, a, b) = (2, 3, 4, 5);
    assert_eq!(level.models[b].x, 6);

    // Push `a` left once, then turn and swim out to the right.
    let mut room = Room::new(Arc::clone(&level)).unwrap();
    let moves = (1..20)
        .map(|k| format!("ll{}", "r".repeat(k)))
        .find(|m| SolutionValidator::validate(&mut room, m).solved)
        .expect("a push and a swim out solve the stack level");

    let corridor = Corridor::build(&lvl.json, &level, &moves, 0).unwrap_or_else(|e| panic!("{e}"));
    assert!(!corridor.region[(2 * 13 + 6) as usize], "b lies outside the region");
    assert_eq!(corridor.frozen, vec![d, c]);
    assert_eq!(corridor.json.models[b].kind, "item_light");
    assert_eq!(corridor.json.models[a].kind, "item_light");
    assert!(corridor.contains(6, 2) && corridor.contains(6, 3), "b's cell and the column below are kept");
    assert!(!corridor.contains(6, 1), "above b stays closed");
    check_structure("stack", &level, &corridor);
}

fn rejects_a_negative_margin() {
    let lvl = LvlFormat::parse("fall", FALL).unwrap();
    let level = Arc::new(Level::build(&lvl.json).unwrap());
    let err = Corridor::build(&lvl.json, &level, "", -1).unwrap_err();
    assert!(err.contains("margin"), "{err}");
}
