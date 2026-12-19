//! briefcase with its tutorial (`tutorial`, solver/docs/052): the length, the script the
//! moves come from, and the search against the full-state oracle.

mod common;

use std::collections::VecDeque;
use std::sync::Arc;

use common::reference_bfs;
use ff_physics::{Level, LvlFormat, Room, SolutionValidator};
use ff_search::layer_search::{self, LayerOptions, LayerResult, Outcome};
use ff_search::level_reduction::LevelReduction;
use ff_search::tutorial::{BRIEFCASE, Tutorial, solve};
use ff_testkit::{Trial, case, known_bug_if, run};

const CLASS: &str = "TutorialTests";

/// A place no fish gets to.
const NEVER: Tutorial = Tutorial { small: (-9, -9), big: (-9, -9), moves: "" };

fn main() {
    let mut trials: Vec<Trial> = vec![
        case(format!("{CLASS}::Briefcase_Takes225Moves"), briefcase),
        case(format!("{CLASS}::Briefcase_ByTheRulesAloneIsShorterAndNotAllowed"), by_the_rules_alone),
        case(format!("{CLASS}::Briefcase_PlaysWhatTheScriptPlays"), as_in_the_script),
        case(format!("{CLASS}::Room_TheTutorialCountsOrIsAvoided"), small_room),
    ];
    for micro in ff_testkit::micro_levels() {
        let trial = case(format!("{CLASS}::Micro_FindsTheOptimum::{}", micro.name), || {
            let level = Arc::new(micro.build());
            let reduction = LevelReduction::compute(&level).unwrap();
            let optimum = reference_bfs::for_level(micro).optimum();
            let found = search(&level, &reduction, &NEVER, 10_000);
            assert_eq!(found.moves.map(|m| m.len() as i32), optimum, "{}", micro.name);
        });
        trials.push(known_bug_if(micro.known_bug("matrix:astar").is_some(), trial));
    }

    run(trials);
}

fn search(level: &Arc<Level>, reduction: &LevelReduction, tutorial: &Tutorial, bound: i32) -> LayerResult {
    let result = solve(level, reduction, tutorial, &LayerOptions { bound, ..LayerOptions::default() }).unwrap();
    let mut room = Room::new(Arc::clone(level)).unwrap();
    if let Some(moves) = &result.moves {
        assert!(SolutionValidator::validate(&mut room, moves).solved, "{moves} does not solve it");
        assert!(tutorial.allows(&mut room, moves), "{moves} ignores the tutorial");
        assert_eq!((result.outcome, result.least_moves), (Outcome::Solved, moves.len() as i32));
    } else {
        assert_eq!((result.outcome, result.least_moves), (Outcome::Exhausted, bound + 1));
    }

    result
}

fn briefcase() {
    let level = common::load("briefcase");
    let recorded = common::solution("briefcase");
    let reduction = LevelReduction::verified(&level, Some(&recorded)).unwrap();
    assert!(search(&level, &reduction, &BRIEFCASE, 224).moves.is_none());
    for bound in [225, 226] {
        let moves = search(&level, &reduction, &BRIEFCASE, bound).moves.expect("a solution");
        assert_eq!(moves.len(), 225);
        // It gets there in 125 moves, and needs 78 from the save.
        assert_eq!(moves.find(BRIEFCASE.moves), Some(125), "{moves}");
    }

    let mut room = Room::new(Arc::clone(&level)).unwrap();
    assert_eq!(recorded.len(), 225);
    assert!(BRIEFCASE.allows(&mut room, &recorded), "the recorded solution");
    assert!(!BRIEFCASE.allows(&mut room, &recorded[..224]), "not solved yet");
}

fn by_the_rules_alone() {
    let level = common::load("briefcase");
    let reduction = LevelReduction::verified(&level, Some(&common::solution("briefcase"))).unwrap();
    let options = LayerOptions { bound: 225, ..LayerOptions::default() };
    let moves = layer_search::solve(&level, &reduction, &options).unwrap().moves.expect("a solution");
    assert_eq!(moves.len(), 219);
    assert_eq!(search(&level, &reduction, &NEVER, 225).least_moves, 219);
    let mut room = Room::new(Arc::clone(&level)).unwrap();
    assert!(SolutionValidator::validate(&mut room, &moves).solved);
    assert!(!BRIEFCASE.allows(&mut room, &moves), "{moves}");
}

/// Reads the place from the level's script, and what the script does there up to the save.
fn as_in_the_script() {
    let read = |file: &str| {
        let path = ff_testkit::repo_path(&format!("legacy/script/briefcase/{file}"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let ((x, y), (big_x, big_y)) = (BRIEFCASE.small, BRIEFCASE.big);
    let place = format!("small.X == {x} and small.Y == {y} and big.X == {big_x} and big.Y == {big_y} then");
    assert!(read("code.lua").contains(&place), "{place}");

    // To the trigger along the recorded solution. Both fish face left there.
    let mut room = Room::new(common::load("briefcase")).unwrap();
    for symbol in common::solution("briefcase").chars() {
        assert!(room.apply_move(symbol));
        if BRIEFCASE.starts(&room) {
            break;
        }
    }

    assert!(BRIEFCASE.starts(&room));
    let start = room.capture();
    let script = read("demo_help.lua");
    let (_, commands) = script.split_once("-- line 9").expect("the first command");
    let (commands, _) = commands.split_once("level_action_save()").expect("the save");
    let mut moves = String::new();
    for line in commands.lines() {
        if let Some(symbol) = line.trim().strip_prefix("showMove('") {
            let symbol = symbol.chars().next().unwrap();
            assert!(room.apply_move(symbol), "{line}");
            moves.push(symbol);
        } else if let Some((who, to)) = line.split_once("MoveXY(") {
            let (to, _) = to.split_once(')').unwrap();
            let (x, y) = to.split_once(", ").unwrap();
            let (x, y) = (x.parse::<i16>().unwrap(), y.parse::<i16>().unwrap());
            let unit = usize::from(who.ends_with("big"));
            let (width, height) = [(3, 1), (4, 2)][unit];
            let unit = room.level().units[unit];
            loop {
                let at = room.state(unit.model);
                let (at_x, at_y) = (at.x, at.y);
                let is_water = |x: i16, y: i16| room.get_model(i32::from(x), i32::from(y)) == Room::EMPTY;
                let symbol = if at_x > x && is_water(at_x - 1, at_y) {
                    unit.left
                } else if at_x < x && is_water(at_x + width, at_y) {
                    unit.right
                } else if at_y > y && is_water(at_x, at_y - 1) {
                    unit.up
                } else if at_y < y && is_water(at_x, at_y + height) {
                    unit.down
                } else {
                    assert_eq!((at_x, at_y), (x, y), "{line}");
                    break;
                };
                assert!(room.apply_move(symbol), "{line}");
                moves.push(symbol);
            }
        }
    }

    assert_eq!(moves, BRIEFCASE.moves);
    let saved = room.capture();
    room.restore_from(&start);
    assert_eq!(BRIEFCASE.play(&mut room), moves);
    assert_eq!(room.capture().models(), saved.models());

    // The big fish turns first if it has to.
    room.restore_from(&start);
    assert!(room.apply_move('R') && room.last_move_was_turn() && BRIEFCASE.starts(&room));
    assert_eq!(BRIEFCASE.play(&mut room), format!("L{moves}"));
}

/// A shaft, and the small fish under the big one, so it has to go first. A step down starts
/// a tutorial. Going round that costs two moves, a turn and a step to the right.
fn small_room() {
    let text = "# s: fish_small <\n# B: fish_big <\n\
                XXXXXXXX\nXXBBBBXX\nXXBBBBXX\nXXsss.XX\nXX....XX\nXX....XX\nXX....XX\n";
    let level = Arc::new(Level::build(&LvlFormat::parse("tutorial-room", text).unwrap().json).unwrap());
    let reduction = LevelReduction::compute(&level).unwrap();
    let free = search(&level, &reduction, &NEVER, 60).least_moves;
    assert_eq!(free, brute_force(&level, &NEVER), "without a tutorial");
    for (moves, more, is_played) in [
        // It goes on the way out anyway.
        ("d", 0, true),
        // It turns the fish first.
        ("rd", 1, true),
        // It goes right and back. The way round is shorter.
        ("rrlld", 2, false),
        // It goes back to where it came from.
        ("u", 2, false),
        // It ends where the way round has to pass, two moves later than that gets there.
        ("rru", 2, false),
    ] {
        let tutorial = Tutorial { small: (2, 4), big: (2, 1), moves };
        assert_eq!(brute_force(&level, &tutorial), free + more, "{moves}: the plain search");
        assert!(search(&level, &reduction, &tutorial, free + more - 1).moves.is_none(), "{moves}");
        for bound in [free + more, 60] {
            let found = search(&level, &reduction, &tutorial, bound).moves.expect("a solution");
            assert_eq!(found.len() as i32, free + more, "{moves}, within {bound}: {found}");
            assert!(more == 0 || found.starts_with(&format!("d{moves}")) == is_played, "{moves}: {found}");
        }
    }
}

/// The shortest length by single moves: a state is the room's and the moves the tutorial
/// still has to make.
fn brute_force(level: &Arc<Level>, tutorial: &Tutorial) -> i32 {
    let mut room = Room::new(Arc::clone(level)).unwrap();
    let key = |room: &Room| {
        let mut key = vec![0; level.mutable_models.len() * 5];
        room.write_state_key(&mut key);
        key
    };
    let mut seen = std::collections::HashSet::from([(key(&room), String::new())]);
    let mut queue = VecDeque::from([(room.capture(), String::new(), 0)]);
    while let Some((state, forced, depth)) = queue.pop_front() {
        let tried: Vec<char> = match forced.chars().next() {
            Some(symbol) => vec![symbol],
            None => "udlrUDLR".chars().collect(),
        };
        for symbol in tried {
            room.restore_from(&state);
            if !room.apply_move(symbol) {
                assert!(forced.is_empty(), "{tutorial:?} cannot go on with {forced}");
                continue;
            }

            let mut rest: String = forced.chars().skip(1).collect();
            let at = |unit: usize| {
                let fish = room.state(level.units[unit].model);
                ((fish.x, fish.y), fish.is_left)
            };
            let ((small, small_left), (big, big_left)) = (at(0), at(1));
            if forced.is_empty() && (small, big) == (tutorial.small, tutorial.big) {
                rest = tutorial.moves.to_string();
                if !small_left {
                    rest.insert(0, 'l');
                }
                if !big_left {
                    rest.insert(0, 'L');
                }
            }

            if rest.is_empty() && room.is_solved() {
                return depth + 1;
            }

            if room.is_solvable() && seen.insert((key(&room), rest.clone())) {
                queue.push_back((room.capture(), rest, depth + 1));
            }
        }
    }

    panic!("{tutorial:?}: no solution")
}
