//! Port of `StuckAnalysisTests.cs`. The dead-end detector discards states
//! outright, so a false positive silently costs a solution: these check that it
//! fires where it should and never anywhere along a real solution. All run it
//! in the configuration the solver uses, `fish_anywhere: true`.

use std::sync::Arc;

use ff_physics::{Level, Room, Weight};
use ff_search::stuck_analysis::StuckAnalysis;
use ff_testkit::{Trial, case, run};

const CLASS: &str = "StuckAnalysisTests";

fn solution(level: &str) -> String {
    ff_testkit::corpus()
        .try_read_original_solution(level)
        .unwrap_or_else(|| panic!("no reference solution for {level}"))
}

fn load(level: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(level).unwrap())
}

fn main() {
    let corpus = ff_testkit::corpus();
    let levels = corpus.levels_with_solutions().unwrap();
    let mut trials: Vec<Trial> = Vec::new();

    // Opening `society` with the big fish going right drops the heavy bar into a
    // one-wide well; the big fish is left with no route to the exit.
    trials.push(case(format!("{CLASS}::SocietyIsUnsolvableOnceTheBarIsInTheWell"), || {
        let level = load("society");
        let mut room = Room::new(level.clone()).unwrap();

        assert!(room.apply_move('R'), "turn");
        assert!(room.apply_move('R'), "push the bar off its ledge");
        assert!(room.is_solvable(), "no fish has died - the old test cannot see this");

        let mobile = StuckAnalysis::mobile(&level, &room, true);
        let solid = StuckAnalysis::solid_cells(&level, &room, &mobile);

        let bar = find_model(&level, &room, "item_heavy", 7, 9);
        assert!(!mobile[bar], "the bar is in a well it cannot be pushed or lifted out of");

        let bigs: Vec<usize> =
            level.units.iter().filter(|u| level.models[u.model].power >= Weight::Heavy).map(|u| u.model).collect();
        assert_eq!(bigs.len(), 1);
        let big = bigs[0];
        let s = room.state(big);
        let can_leave = StuckAnalysis::can_still_leave(&level, &room, &solid, big);
        assert!(
            !can_leave[(s.y as i32 * level.width + s.x as i32) as usize],
            "the big fish can no longer reach any border, so the level is over"
        );
    }));

    for name in &levels {
        let name = name.clone();
        trials.push(case(format!("{CLASS}::StartingPositionsAreNeverCalledDead::{name}"), move || {
            let level = load(&name);
            let room = Room::new(level.clone()).unwrap();
            assert_alive(&level, &room, &name, -1);
        }));
    }

    // Every level, every eighth state, the offset rotating with the name length.
    for name in &levels {
        let name = name.clone();
        trials.push(case(format!("{CLASS}::NeverFiresAnywhereAlongAReferenceSolution::{name}"), move || {
            let level = load(&name);
            let moves = solution(&name);
            let mut room = Room::new(level.clone()).unwrap();
            // C# `levelName.Length` counts UTF-16 units; level names are ASCII.
            let offset = name.len() % 8;
            for (i, symbol) in moves.chars().enumerate() {
                assert!(room.apply_move(symbol), "{name}: move {i} was rejected");
                if room.is_solved() {
                    break;
                }

                if i % 8 == offset {
                    assert_alive(&level, &room, &name, i as i64);
                }
            }
        }));
    }

    run(trials);
}

fn assert_alive(level: &Level, room: &Room, name: &str, mv: i64) {
    let mobile = StuckAnalysis::mobile(level, room, true);
    let solid = StuckAnalysis::solid_cells(level, room, &mobile);

    for unit in level.units.iter() {
        let s = room.state(unit.model);
        if s.is_out || !s.is_alive {
            continue;
        }

        let can_leave = StuckAnalysis::can_still_leave(level, room, &solid, unit.model);
        assert!(
            can_leave[(s.y as i32 * level.width + s.x as i32) as usize],
            "{name}: after move {mv} the analysis says the fish at ({},{}) can never leave, but the recorded \
             solution goes on to finish the level",
            s.x,
            s.y
        );
    }
}

fn find_model(level: &Level, room: &Room, kind: &str, x: i16, y: i16) -> usize {
    (0..level.model_count())
        .find(|&i| {
            let s = room.state(i);
            level.models[i].kind == kind && s.x == x && s.y == y
        })
        .unwrap_or_else(|| panic!("no {kind} at ({x},{y})"))
}
