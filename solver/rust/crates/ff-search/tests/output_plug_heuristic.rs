//! Port of `OutputPlugHeuristicTests.cs`: windoze's output plug (`spuntik`).
//! A fish pushing left into it leaves the room; spent after two fish, it becomes
//! a normal item. In `windoze-bonus` it is the only way out, so the reduction
//! must never freeze it and the exit bound must count it as an exit.

use std::sync::Arc;

use ff_physics::{Dir, Level, Room};
use ff_search::exit_heuristic::ExitHeuristic;
use ff_search::level_reduction::LevelReduction;
use ff_testkit::{Trial, case, run};

const CLASS: &str = "OutputPlugHeuristicTests";

fn windoze_solution() -> String {
    ff_testkit::corpus().try_read_solution("windoze").expect("windoze solution")
}

fn load(level: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(level).unwrap())
}

fn plug_model(level: &Level) -> usize {
    let plugs: Vec<usize> = (0..level.model_count()).filter(|&i| level.models[i].out_dir != Dir::No).collect();
    assert_eq!(plugs.len(), 1, "exactly one plug");
    plugs[0]
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();

    for name in ["windoze-bonus", "windoze"] {
        trials.push(case(format!("{CLASS}::Plug_IsNeverFrozen::{name}"), move || {
            let level = load(name);
            let reduction = LevelReduction::compute(&level).unwrap();
            let plug = plug_model(&level);

            assert!(!reduction.is_frozen(plug), "a plug with capacity left must stay in the state key");
            assert!(reduction.mobile_models.contains(&plug));
            assert!(
                !reduction.walls.iter().enumerate().any(|(cell, &solid)| solid && is_plug_cell(&level, plug, cell)),
                "a plug's cells are not wall"
            );
        }));
    }

    trials.push(case(format!("{CLASS}::BonusRoom_ExitBound_IsFiniteAndNeverAboveTheMovesLeft"), || {
        let level = load("windoze-bonus");
        let heuristic = ExitHeuristic::new(&level, &LevelReduction::compute(&level).unwrap());

        // Moves 163-326 of windoze's own solution: the extra couple's part.
        let moves: String = windoze_solution().chars().skip(163).take(164).collect();
        assert_eq!(moves.chars().count(), 164);
        assert_admissible_along(&level, &heuristic, &moves, true);
        assert!(heuristic.estimate(&Room::new(level.clone()).unwrap()) > 0);
    }));

    trials.push(case(format!("{CLASS}::FullWindoze_ExitBound_NeverAboveTheMovesLeft"), || {
        let level = load("windoze");
        let heuristic = ExitHeuristic::new(&level, &LevelReduction::compute(&level).unwrap());
        assert_admissible_along(&level, &heuristic, &windoze_solution(), true);
    }));

    run(trials);
}

fn assert_admissible_along(level: &Arc<Level>, heuristic: &ExitHeuristic, moves: &str, expect_solved: bool) {
    let mut room = Room::new(level.clone()).unwrap();
    let total = moves.chars().count();
    for (i, symbol) in moves.chars().enumerate() {
        let h = heuristic.estimate(&room);
        let left = (total - i) as i32;
        assert!(h <= left, "bound {h} at move {i} exceeds the {left} moves left");
        assert!(room.apply_move(symbol), "move {i} '{symbol}' failed");
    }

    assert_eq!(expect_solved, room.is_solved());
    assert_eq!(0, heuristic.estimate(&room));
}

fn is_plug_cell(level: &Level, plug: usize, cell: usize) -> bool {
    let def = &level.models[plug];
    (0..def.shape.mark_x.len()).any(|m| {
        (def.y as i32 + def.shape.mark_y[m] as i32) * level.width + def.x as i32 + def.shape.mark_x[m] as i32
            == cell as i32
    })
}
