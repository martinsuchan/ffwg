//! Port of `Micro/ReferenceBfs.cs`: the oracle - plain breadth-first search
//! over a micro-level's **entire** state space, built to share as little as
//! possible with the code it judges.
//!
//! - No level reduction, no heuristic, no dead-end rules: just
//!   `Room::apply_move` for every symbol from every state.
//! - Its own state key: every field of every model's `ModelState` except
//!   `touch_dir` (write-only). It does not rely on the solver's claim that a
//!   settled state is fully described by position, facing and flags.
//! - The only pruning is a dead fish (`Room::is_solvable`): such a state is
//!   still recorded, but not expanded.
//!
//! Its correctness rests on the physics alone, which the reference solutions
//! pin. It also yields the exact distance-to-goal of every state, which lets
//! heuristics and pruning rules be checked state by state.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use ff_physics::{Level, Room, RoomSnapshot};
use ff_testkit::MicroLevel;

/// The explored graph (C# `StateGraph`).
pub struct StateGraph {
    pub level: Arc<Level>,
    /// Every state reached, index 0 the settled start.
    pub states: Vec<RoomSnapshot>,
    /// Per state: (symbol, successor). Empty for states that were not expanded (solved or unsolvable).
    pub edges: Vec<Box<[(char, usize)]>>,
    pub solved: Vec<bool>,
    pub solvable: Vec<bool>,
    /// Moves from the start (BFS depth).
    pub depth: Vec<i32>,
    /// Exact moves still needed to finish, or [`INFINITE`].
    pub distance_to_goal: Vec<i32>,
    pub parent: Vec<i32>,
    pub parent_move: Vec<char>,
}

/// C# `StateGraph.Infinite`.
pub const INFINITE: i32 = i32::MAX;

impl StateGraph {
    pub fn count(&self) -> usize {
        self.states.len()
    }

    /// The optimal length, or `None` when no state is solved.
    pub fn optimum(&self) -> Option<i32> {
        if self.distance_to_goal[0] == INFINITE { None } else { Some(self.distance_to_goal[0]) }
    }

    /// One shortest solution.
    pub fn optimal_moves(&self) -> Option<String> {
        let mut best: Option<usize> = None;
        for i in 0..self.count() {
            if self.solved[i] && best.is_none_or(|b| self.depth[i] < self.depth[b]) {
                best = Some(i);
            }
        }

        let best = best?;
        let mut path = Vec::new();
        let mut i = best;
        while self.parent[i] >= 0 {
            path.push(self.parent_move[i]);
            i = self.parent[i] as usize;
        }

        path.reverse();
        Some(path.into_iter().collect())
    }
}

/// Why a graph could not be built (C# throws `InvalidDataException` /
/// `InvalidOperationException`; the fuzzer catches both).
#[derive(Debug)]
pub enum ExploreError {
    /// The room cannot be built (an occupied start cell, ...).
    InvalidData(String),
    /// More states than the cap.
    TooBig(String),
}

impl std::fmt::Display for ExploreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExploreError::InvalidData(m) | ExploreError::TooBig(m) => f.write_str(m),
        }
    }
}

/// C# `ReferenceBfs.For`: the graph for a micro-level, built once per test
/// binary (keyed by name, like C#). Panics if it cannot be built.
pub fn for_level(micro: &MicroLevel) -> Arc<StateGraph> {
    type Cell = Arc<OnceLock<Arc<StateGraph>>>;
    static CACHE: OnceLock<Mutex<HashMap<String, Cell>>> = OnceLock::new();
    let cell = {
        let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(cache.entry(micro.name.clone()).or_default())
    };

    Arc::clone(cell.get_or_init(|| {
        Arc::new(explore(Arc::new(micro.build()), 400_000).unwrap_or_else(|e| panic!("{}: {e}", micro.name)))
    }))
}

/// C# `ReferenceBfs.Explore(level, maxStates = 400_000)`.
pub fn explore(level: Arc<Level>, max_states: usize) -> Result<StateGraph, ExploreError> {
    let mut room = Room::new(Arc::clone(&level)).map_err(|e| ExploreError::InvalidData(e.to_string()))?;
    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let symbol_count = room.get_move_symbols(&mut symbols);

    let mut index: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut states: Vec<RoomSnapshot> = Vec::new();
    let mut edges: Vec<Box<[(char, usize)]>> = Vec::new();
    let mut solved: Vec<bool> = Vec::new();
    let mut solvable: Vec<bool> = Vec::new();
    let mut depth: Vec<i32> = Vec::new();
    let mut parent: Vec<i32> = Vec::new();
    let mut parent_move: Vec<char> = Vec::new();

    macro_rules! add {
        ($from:expr, $mv:expr, $d:expr) => {{
            let key = key(&room);
            match index.get(&key) {
                Some(&existing) => existing,
                None => {
                    if states.len() >= max_states {
                        return Err(ExploreError::TooBig(format!(
                            "{}: more than {} states - too big for a micro-level oracle",
                            level.name,
                            super::n0(max_states as i64)
                        )));
                    }

                    let id = states.len();
                    index.insert(key, id);
                    states.push(room.capture());
                    edges.push(Box::new([]));
                    solved.push(room.is_solved());
                    solvable.push(room.is_solvable());
                    depth.push($d);
                    parent.push($from);
                    parent_move.push($mv);
                    id
                }
            }
        }};
    }

    add!(-1, '\0', 0);

    let mut successors: Vec<(char, usize)> = Vec::with_capacity(symbol_count);
    let mut id = 0;
    while id < states.len() {
        if solved[id] || !solvable[id] {
            id += 1;
            continue;
        }

        successors.clear();
        for &symbol in &symbols[..symbol_count] {
            room.restore_from(&states[id]);
            if room.apply_move(symbol) {
                let target = add!(id as i32, symbol, depth[id] + 1);
                successors.push((symbol, target));
            }
        }

        edges[id] = successors.as_slice().into();
        id += 1;
    }

    // Exact distance to the nearest solved state: BFS backwards over the
    // explicit graph from every solved state at once.
    let n = states.len();
    let mut reverse: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        for &(_, target) in edges[i].iter() {
            reverse[target].push(i);
        }
    }

    let mut distance = vec![INFINITE; n];
    let mut queue = VecDeque::new();
    for i in 0..n {
        if solved[i] {
            distance[i] = 0;
            queue.push_back(i);
        }
    }

    while let Some(t) = queue.pop_front() {
        for &s in &reverse[t] {
            if distance[s] == INFINITE {
                distance[s] = distance[t] + 1;
                queue.push_back(s);
            }
        }
    }

    Ok(StateGraph { level, states, edges, solved, solvable, depth, distance_to_goal: distance, parent, parent_move })
}

/// Every field of every model except `touch_dir`.
fn key(room: &Room) -> Vec<u8> {
    let n = room.model_count();
    let mut bytes = vec![0u8; n * 12];
    for i in 0..n {
        let m = room.state(i);
        let o = i * 12;
        bytes[o] = m.x as u8;
        bytes[o + 1] = (m.x >> 8) as u8;
        bytes[o + 2] = m.y as u8;
        bytes[o + 3] = (m.y >> 8) as u8;
        bytes[o + 4] = m.weight as u8;
        bytes[o + 5] = (m.is_alive as u8)
            | (m.is_out as u8) << 1
            | (m.is_lost as u8) << 2
            | (m.is_left as u8) << 3
            | (m.busy as u8) << 4
            | (m.ready_to_die as u8) << 5
            | (m.ready_to_turn as u8) << 6
            | (m.ready_to_active as u8) << 7;
        bytes[o + 6] = (m.pushing as u8) | (m.last_fall as u8) << 1;
        bytes[o + 7] = m.out_dir as u8;
        bytes[o + 8] = m.out_capacity as u8;
        bytes[o + 9] = m.dir as u8;
        bytes[o + 10] = m.out_depth as u8;
        bytes[o + 11] = m.death_rounds_left;
    }

    bytes
}
