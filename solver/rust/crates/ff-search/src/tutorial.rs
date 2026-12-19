//! briefcase, whose script plays a part of the level itself (solver/docs/052). Not in C#.
//!
//! Once the small fish is at (25, 23) and the big one at (27, 21), the level shows how it
//! is to be solved. It swims the fish to another place, saves the game there and goes on
//! showing. The player can only restart and load that save. So a step onto those two
//! cells costs the tutorial's moves too and leads to where it saves. [`solve`] counts it
//! so; by the rules alone the level has a shorter solution, which nobody can play.
//!
//! Waiting for the end of the tutorial instead gains nothing: from its save on it makes
//! moves the player could make as well.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use ff_physics::{Level, Room};

use crate::exit_heuristic::ExitHeuristic;
use crate::layer_search::{LayerOptions, LayerResult, Outcome};
use crate::level_reduction::LevelReduction;
use crate::memory_guard::MemoryGuard;
use crate::relaxed_distance::RelaxedDistance;
use crate::solver::{group, move_symbols};

/// Where a level's script takes over, and what it does up to its save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tutorial {
    pub small: (i16, i16),
    pub big: (i16, i16),
    /// The moves it makes from there if both fish face left. A fish that does not turns first.
    pub moves: &'static str,
}

/// legacy/script/briefcase: `code.lua` has the place, `demo_help.lua` the moves.
pub const BRIEFCASE: Tutorial = Tutorial { small: (25, 23), big: (27, 21), moves: "llllllllddLLLLLLLLLDLD" };

impl Tutorial {
    /// The tutorial of a level of the game, if it has one.
    pub fn of(level: &str) -> Option<Tutorial> {
        (level == "briefcase").then_some(BRIEFCASE)
    }

    pub fn starts(&self, room: &Room) -> bool {
        self.fish(room).is_some_and(|fish| {
            let at = |model: usize| (room.state(model).x, room.state(model).y);
            fish.map(at) == [self.small, self.big]
        })
    }

    /// Plays it in a room where it starts, and returns its moves.
    ///
    /// The script looks for its way as it goes, so items in other places could change it.
    /// Where the moves are not possible, that is the case, and this panics.
    pub fn play(&self, room: &mut Room) -> String {
        let [small, big] = self.fish(room).expect("a tutorial needs both fish");
        let mut moves = String::new();
        for (fish, left) in [(big, 'L'), (small, 'l')] {
            if !room.state(fish).is_left {
                moves.push(left);
            }
        }

        moves.push_str(self.moves);
        for symbol in moves.chars() {
            assert!(room.apply_move(symbol), "the tutorial cannot make its move '{symbol}' of {moves}");
        }

        moves
    }

    /// Whether the game lets a player make these moves and they solve the level: wherever
    /// the tutorial starts, its own moves have to follow.
    pub fn allows(&self, room: &mut Room, moves: &str) -> bool {
        room.reset();
        let mut left = moves.chars();
        while let Some(symbol) = left.next() {
            if !room.apply_move(symbol) {
                return false;
            }

            if self.starts(room) {
                let Some(rest) = left.as_str().strip_prefix(&self.play(room)) else { return false };
                left = rest.chars();
            }
        }

        room.is_solved()
    }

    /// The models of the small and the big fish.
    fn fish(&self, room: &Room) -> Option<[usize; 2]> {
        let units = &room.level().units;
        let of = |up: char| units.iter().find(|u| u.up == up).map(|u| u.model);
        Some([of('u')?, of('U')?])
    }
}

/// A state, and how it was reached first.
struct Node {
    key: Rc<[u8]>,
    moves: i32,
    parent: u32,
    symbol: char,
    solved: bool,
}

/// Searches for a solution of at most `options.bound` moves that the game allows, as
/// [`crate::layer_search::solve`] does for the other levels.
///
/// It goes layer by layer too, but a step onto the tutorial lands several layers on. It
/// keeps every state with its path, the way the fish face included, and leaves out only
/// what cannot be solved within the bound. That is enough for briefcase: some 300 thousand
/// states. Threads, tables and the stuck-item rule of the options have no effect.
pub fn solve(
    level: &Arc<Level>,
    reduction: &LevelReduction,
    tutorial: &Tutorial,
    options: &LayerOptions,
) -> ff_physics::Result<LayerResult> {
    let started = Instant::now();
    let mobile = &reduction.mobile_models;
    let heuristic = ExitHeuristic::new(level, reduction);
    let lease = options.memory.as_ref().map(MemoryGuard::register);
    let mut room = Room::new(Arc::clone(level))?;
    let symbols = move_symbols(level, &room)?;
    assert!(!tutorial.starts(&room), "{}: the tutorial starts at once", level.name);

    let mut buffer = vec![0; reduction.state_key_size()];
    room.write_state_key_for(&mut buffer, mobile);
    let start: Rc<[u8]> = buffer.as_slice().into();
    let mut known: HashMap<Rc<[u8]>, u32> = HashMap::from([(Rc::clone(&start), 0)]);
    let mut nodes = vec![Node { key: start, moves: 0, parent: 0, symbol: ' ', solved: room.is_solved() }];
    // The states of each layer, from the one being expanded on.
    let mut layers: Vec<Vec<u32>> = vec![Vec::new(); options.bound.max(0) as usize + 1];
    layers[0].push(0);

    let mut result = LayerResult {
        outcome: Outcome::Exhausted,
        status: format!("no solution within {} moves", options.bound),
        moves: None,
        least_moves: options.bound + 1,
        expanded: 0,
        generated: 0,
        stored: 1,
        layers: Vec::new(),
        layouts: 1,
        bytes: 0,
        elapsed: Default::default(),
    };
    let mut next_report = options.progress_seconds;
    for depth in 0..=options.bound {
        // A state may have been reached again in fewer moves since.
        let mut layer = std::mem::take(&mut layers[depth as usize]);
        layer.retain(|&i| nodes[i as usize].moves == depth);
        if let Some(&goal) = layer.iter().find(|&&i| nodes[i as usize].solved) {
            let moves = path_to(&mut room, tutorial, &nodes, goal);
            assert_eq!(moves.len(), depth as usize, "tutorial: moves are missing");
            (result.outcome, result.status, result.least_moves) = (Outcome::Solved, "solved".into(), depth);
            result.moves = Some(moves);
            break;
        }

        result.bytes = (nodes.len() * (2 * size_of::<Node>() + buffer.len())) as u64;
        let elapsed = started.elapsed();
        let stop = if result.expanded >= options.max_nodes.max(0) as u64 {
            Some("node limit reached".to_string())
        } else if options.time_limit.is_some_and(|limit| elapsed > limit) {
            Some("time limit reached".to_string())
        } else {
            let why = lease.as_ref().and_then(|l| l.should_stop(result.bytes as i64));
            why.map(|why| format!("memory limit reached ({why})"))
        };
        if let Some(why) = stop {
            (result.outcome, result.status, result.least_moves) = (Outcome::Stopped, why, depth);
            break;
        }

        if let Some(progress) = &options.progress
            && elapsed.as_secs_f64() >= next_report
        {
            let (expanded, stored) = (group(result.expanded as i64), group(nodes.len() as i64));
            progress(&format!(
                "  {:>6.0}s  move {depth:>3}/{:<3}  expanded {expanded:>13}  stored {stored:>13}",
                elapsed.as_secs_f64(),
                options.bound
            ));
            next_report = elapsed.as_secs_f64() + options.progress_seconds;
        }

        result.layers.push(layer.len() as u64);
        result.expanded += layer.len() as u64;
        for i in layer {
            for &symbol in &symbols {
                room.restore_mobile(&nodes[i as usize].key, mobile);
                if !room.apply_move(symbol) {
                    continue;
                }

                result.generated += 1;
                let mut moves = depth + 1;
                if tutorial.starts(&room) && room.is_solvable() {
                    moves += tutorial.play(&mut room).len() as i32;
                }

                if let Err(message) = reduction.throw_if_frozen_moved(&room) {
                    panic!("{message}");
                }

                let solved = room.is_solved();
                let left = if solved {
                    0
                } else if room.is_solvable() && !room.cannot_move() {
                    heuristic.estimate(&room)
                } else {
                    RelaxedDistance::UNREACHABLE
                };
                if left >= RelaxedDistance::UNREACHABLE || moves + left > options.bound {
                    continue;
                }

                room.write_state_key_for(&mut buffer, mobile);
                let at = match known.get(buffer.as_slice()) {
                    Some(&at) if nodes[at as usize].moves <= moves => continue,
                    Some(&at) => {
                        let node = &mut nodes[at as usize];
                        (node.moves, node.parent, node.symbol) = (moves, i, symbol);
                        at
                    }
                    None => {
                        let (key, at): (Rc<[u8]>, _) = (buffer.as_slice().into(), nodes.len() as u32);
                        known.insert(Rc::clone(&key), at);
                        nodes.push(Node { key, moves, parent: i, symbol, solved });
                        at
                    }
                };
                layers[moves as usize].push(at);
            }
        }
    }

    while result.layers.last() == Some(&0) {
        result.layers.pop();
    }

    result.stored = nodes.len() as u64;
    let is_fish = |model: usize| level.units.iter().any(|u| u.model == model);
    let items: Vec<usize> = (0..mobile.len()).filter(|&slot| !is_fish(mobile[slot])).collect();
    let layout = |node: &Node| items.iter().flat_map(|&slot| node.key[slot * 5..][..5].to_vec()).collect::<Vec<u8>>();
    result.layouts = nodes.iter().map(layout).collect::<HashSet<_>>().len() as u64;
    result.elapsed = started.elapsed();
    Ok(result)
}

/// The moves to a state, the tutorial's included.
fn path_to(room: &mut Room, tutorial: &Tutorial, nodes: &[Node], goal: u32) -> String {
    let mut symbols = Vec::new();
    let mut at = goal;
    while at != 0 {
        symbols.push(nodes[at as usize].symbol);
        at = nodes[at as usize].parent;
    }

    room.reset();
    let mut moves = String::new();
    for &symbol in symbols.iter().rev() {
        assert!(room.apply_move(symbol), "tutorial: move {} is missing", moves.len() + 1);
        moves.push(symbol);
        if tutorial.starts(room) {
            moves.push_str(&tutorial.play(room));
        }
    }

    moves
}
