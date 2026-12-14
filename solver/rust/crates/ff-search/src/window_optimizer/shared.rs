//! What every worker reads and none writes (C# `WindowOptimizer.Shared`), the
//! trajectory of a move string and its replayer.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use ff_physics::{Dir, GoalKind, Level, Room, RoomSnapshot, UnitDef};

use super::{AtomicBlock, WindowError, WindowHeuristic, WindowOptions};
use crate::item_symmetry::ItemSymmetry;
use crate::level_reduction::LevelReduction;
use crate::relaxed_distance::RelaxedDistance;
use crate::solver_key::SolverKey;
use crate::state_key_codec::StateKeyCodec;

// The move byte, as in the solver: the symbol index, and how it was made.
pub(super) const MOVE_SYMBOL: u8 = 0x3F;
pub(super) const MADE_BY_TURN: u8 = 0x40; // a fast turn on the spot
pub(super) const MADE_BY_FISH_STEP: u8 = 0x80; // a fast step: only the fish moved

/// A fish in the room in the target but out now: it can never come back.
pub(super) const IMPOSSIBLE: i32 = i32::MAX / 4;

pub(super) struct Shared {
    pub level: Arc<Level>,
    pub reduction: LevelReduction,
    pub mobile: Vec<usize>,
    /// C#'s compact key (`StateKeyCodec::legacy`): window identities are built
    /// from it ([`Replayer`]), and they persist in `--state` files C# shares.
    /// Stateless between calls, so the workers share it.
    pub codec: StateKeyCodec,
    /// The key of a window's own state table (solver/docs/049): the A*'s, with
    /// position tables and the item layouts interned. Each [`super::search::WindowSearch`]
    /// takes a copy with its own layout table; it never leaves the search.
    pub search_key: SolverKey,
    pub skip_reversals: bool,
    pub heuristic: WindowHeuristic,
    /// The level has an output plug, so a fish's way out has no bound.
    pub fish_leave_anywhere: bool,
    /// Cells that never change: the bound's relaxed room.
    pub walls: Vec<bool>,
    /// The mobile models that are not fish.
    pub item_models: Vec<usize>,
    /// Per item, the largest x and y at which it is wholly inside the room (at least 0).
    pub item_max: Vec<(i32, i32)>,
    /// For each item (an index into `item_models`), the items whose target it may end on.
    pub item_twins: Vec<Arc<[usize]>>,
    /// Per-window budget of thread processor time (100 ns ticks); `i64::MAX` for none.
    pub window_ticks: i64,
    /// Per-window memory budget in bytes; `i64::MAX` for none.
    pub window_memory_limit: i64,
    pub symbols: Vec<char>,
    /// Per entry of `symbols`, the key slot of the fish it moves (four
    /// symbols per fish; the block's token has none).
    pub fish_slot: Vec<Option<usize>>,
    /// Per entry of `symbols`: whether a window may use it; `None` = all.
    pub allowed: Option<Vec<bool>>,
    /// The symbols a window's own moves may use (the block's token included); `None` = all.
    pub window_symbols: Option<String>,
    /// [`WindowOptions::block`], or `None`.
    pub block: Option<AtomicBlock>,
    /// The block's move index in the search: one past the last symbol (-1 without a block).
    pub token_index: i32,
    pub block_pusher: Option<UnitDef>,
    /// Per fish: one the block moves (and nothing else may).
    pub is_block_fish: Option<Vec<bool>>,
    /// Per item (an index into `item_models`): one the block may move.
    pub is_block_item: Vec<bool>,
    pub fish_models: Vec<usize>,
    /// Per fish, the walls-only distance to leaving the room (`None` for a fish
    /// that never leaves) - the bound used when the target has that fish out.
    pub exit_distance: Vec<Option<RelaxedDistance>>,
}

impl Shared {
    pub fn new(level: &Arc<Level>, reduction: LevelReduction, options: &WindowOptions) -> Result<Shared, WindowError> {
        let mobile = reduction.mobile_models.clone();
        let mut codec = StateKeyCodec::legacy(level, &mobile);
        codec.set_canonical(options.merge_identical_items);
        // FFSOLVE_PLAIN_KEY=1 keeps the whole compact key, as in the solver.
        let mut search_key = SolverKey::new(level, &mobile, std::env::var_os("FFSOLVE_PLAIN_KEY").is_none());
        search_key.set_canonical(options.merge_identical_items);
        let window_ticks = options.window_time_limit.map_or(i64::MAX, |t| (t.as_nanos() / 100) as i64);
        let window_memory_limit = options.window_memory_limit.unwrap_or(i64::MAX);

        let room = Room::new(level.clone())?;
        let mut buffer = vec!['\0'; room.move_symbol_count()];
        let count = room.get_move_symbols(&mut buffer);
        let symbols: Vec<char> = buffer[..count].to_vec();
        let mut allowed: Option<Vec<bool>> =
            options.symbols.as_ref().map(|only| symbols.iter().map(|&c| only.contains(c)).collect());
        let mut window_symbols = options.symbols.clone();
        let fish_models: Vec<usize> = level.units.iter().map(|u| u.model).collect();

        // The atomic block: its own symbols are never moves on their own; it is
        // the extra move index symbols.len() (still inside the move byte).
        let mut block = None;
        let mut token_index = -1;
        let mut block_pusher = None;
        let mut is_block_fish = None;
        let mut block_item_models: Option<Vec<bool>> = None;
        if let Some(b) = &options.block {
            if count >= MOVE_SYMBOL as usize || symbols.contains(&b.token) {
                return Err(WindowError::Argument(format!(
                    "{}: the atomic block's token '{}' must not be a move symbol (Parameter 'options')",
                    level.name, b.token
                )));
            }

            if !b.token.is_ascii() || !b.moves.is_ascii() {
                // Rust-only: move strings are indexed by byte (see the module docs).
                return Err(WindowError::Argument(format!(
                    "{}: the atomic block's token and moves must be ASCII (Parameter 'options')",
                    level.name
                )));
            }

            block = Some(b.clone());
            token_index = count as i32;
            let pusher = level.units.iter().position(|u| u.model == b.pusher).ok_or_else(|| {
                WindowError::Argument(format!("{}: model {} is not a fish (Parameter 'options')", level.name, b.pusher))
            })?;
            block_pusher = Some(level.units[pusher]);
            let a: Vec<bool> = symbols
                .iter()
                .enumerate()
                .map(|(i, &c)| allowed.as_ref().is_none_or(|a| a[i]) && !b.moves.contains(c))
                .collect();
            let mut ws: String = symbols.iter().enumerate().filter(|&(i, _)| a[i]).map(|(_, &c)| c).collect();
            ws.push(b.token);
            window_symbols = Some(ws);
            allowed = Some(a);
            is_block_fish =
                Some(level.units.iter().map(|u| u.symbols().iter().any(|&c| b.moves.contains(c))).collect());

            // The items inside the touched model's box at the start (windoze: the
            // bonus window's contents) - the ones the block moves about.
            let (bx, by) = (room.state(b.touched).x as i32, room.state(b.touched).y as i32);
            let box_shape = &level.models[b.touched].shape;
            let mut inside = vec![false; level.models.len()];
            for (i, flag) in inside.iter_mut().enumerate() {
                let (x, y) = (room.state(i).x as i32, room.state(i).y as i32);
                let shape = &level.models[i].shape;
                *flag = i != b.touched
                    && x >= bx
                    && y >= by
                    && x + shape.w <= bx + box_shape.w
                    && y + shape.h <= by + box_shape.h;
            }

            block_item_models = Some(inside);
        }

        // Reversal and the move byte rely on this layout, as in the solver.
        for (u, unit) in level.units.iter().enumerate() {
            if count > MOVE_SYMBOL as usize + 1
                || symbols[4 * u] != unit.up
                || symbols[4 * u + 1] != unit.down
                || symbols[4 * u + 2] != unit.left
                || symbols[4 * u + 3] != unit.right
            {
                return Err(WindowError::InvalidOperation(format!("{}: unexpected move symbol layout", level.name)));
            }
        }

        let heuristic = options.heuristic;

        // A fish can also leave through an output plug (windoze's spuntik),
        // anywhere in the room, not only at the border: then no distance to
        // the border bounds its way out.
        let fish_leave_anywhere = level.models.iter().any(|m| m.out_dir != Dir::No);

        // The proven-immobile items are walls too (as for the main solver's
        // bound); the Manhattan setting keeps the bare walls it always had.
        let walls = if heuristic == WindowHeuristic::Manhattan {
            RelaxedDistance::build_wall_grid(level)
        } else {
            reduction.walls.clone()
        };
        let exit_distance = fish_models
            .iter()
            .map(|&m| {
                matches!(level.models[m].goal, GoalKind::Escape | GoalKind::Out)
                    .then(|| RelaxedDistance::to_exit(level, m, &walls, false, None))
            })
            .collect();

        // The items, and for each the items whose target it may take: with
        // identical items merged, an item may end where its twin was.
        let fish: HashSet<usize> = fish_models.iter().copied().collect();
        let item_models: Vec<usize> = mobile.iter().copied().filter(|m| !fish.contains(m)).collect();
        let slot_of: HashMap<usize, usize> = item_models.iter().enumerate().map(|(i, &m)| (m, i)).collect();
        let item_max = item_models
            .iter()
            .map(|&m| {
                let shape = &level.models[m].shape;
                ((level.width - shape.w).max(0), (level.height - shape.h).max(0))
            })
            .collect();
        let is_block_item = item_models.iter().map(|&m| block_item_models.as_ref().is_some_and(|b| b[m])).collect();
        let mut item_twins: Vec<Arc<[usize]>> = (0..item_models.len()).map(|i| Arc::from(vec![i])).collect();
        if options.merge_identical_items {
            for members in ItemSymmetry::classes(level, &mobile) {
                let slots: Arc<[usize]> = members.iter().filter_map(|&n| slot_of.get(&mobile[n]).copied()).collect();
                for &slot in slots.iter() {
                    item_twins[slot] = slots.clone();
                }
            }
        }

        let fish_slot = (0..symbols.len())
            .map(|i| {
                let fish = level.units[i / 4].model;
                mobile.iter().position(|&m| m == fish)
            })
            .collect();

        Ok(Shared {
            level: level.clone(),
            reduction,
            mobile,
            codec,
            search_key,
            skip_reversals: options.skip_reversals,
            heuristic,
            fish_leave_anywhere,
            walls,
            item_models,
            item_max,
            item_twins,
            window_ticks,
            window_memory_limit,
            fish_slot,
            symbols,
            allowed,
            window_symbols,
            block,
            token_index,
            block_pusher,
            is_block_fish,
            is_block_item,
            fish_models,
            exit_distance,
        })
    }
}

/// The states along a move string, and their canonical keys.
pub(super) struct Trajectory {
    pub states: Vec<RoomSnapshot>,
    /// Canonical compact key of each state, as upper-case hex - window identities are built from them.
    pub keys: Vec<String>,
    pub solved: bool,
}

impl Trajectory {
    /// Whether a spliced string ends where this one did: same final state, solved if this was.
    pub fn ends_like(&self, other: &Trajectory) -> bool {
        self.keys.last() == other.keys.last() && (self.solved || !other.solved)
    }
}

pub(super) struct Replayer {
    room: Room,
    wide: Vec<u8>,
    compact: Vec<u8>,
}

impl Replayer {
    pub fn new(shared: &Shared) -> Result<Replayer, WindowError> {
        Ok(Replayer {
            room: Room::new(shared.level.clone())?,
            wide: vec![0; shared.reduction.state_key_size()],
            compact: vec![0; shared.codec.compact_size()],
        })
    }

    /// Snapshots after every prefix of the move string, or `None` if a move is not possible.
    pub fn run(&mut self, shared: &Shared, moves: &str) -> Option<Trajectory> {
        let mut states = Vec::with_capacity(moves.len() + 1);
        let mut keys = Vec::with_capacity(moves.len() + 1);
        self.room.reset();
        self.add(shared, &mut states, &mut keys);

        for symbol in moves.chars() {
            match &shared.block {
                Some(block) if symbol == block.token => {
                    let before = self.room.capture();
                    let pusher = shared.block_pusher.as_ref().unwrap();
                    if !block.try_play(&mut self.room, pusher, &mut |room| room.restore_from(&before)) {
                        return None;
                    }
                }
                _ => {
                    if !self.room.apply_move(symbol) {
                        return None;
                    }
                }
            }

            self.add(shared, &mut states, &mut keys);
        }

        Some(Trajectory { states, keys, solved: self.room.is_solved() })
    }

    fn add(&mut self, shared: &Shared, states: &mut Vec<RoomSnapshot>, keys: &mut Vec<String>) {
        states.push(self.room.capture());
        self.room.write_state_key_for(&mut self.wide, &shared.mobile);
        shared.codec.encode(&self.wide, &mut self.compact);
        keys.push(hex(&self.compact));
    }
}

/// C# `Convert.ToHexString`: upper case.
pub(super) fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02X}");
    }

    s
}
