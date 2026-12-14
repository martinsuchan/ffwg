//! One worker's search state (C# `WindowOptimizer.WindowSearch`): its own room,
//! table and queue, reused from window to window. Same expansion order as C#:
//! FIFO buckets, the stale-entry skip, the target test on popping, symbols in
//! unit order, the window's reversal rules, the 4096-expansion limit checks.

use std::collections::HashMap;
use std::sync::Arc;

use ff_physics::{ModelState, Room, RoomSnapshot};

use super::shared::{IMPOSSIBLE, MADE_BY_FISH_STEP, MADE_BY_TURN, MOVE_SYMBOL, Shared};
use super::{LadderRung, WindowHeuristic, WindowOutcome};
use crate::bucket_queue::BucketQueue;
use crate::relaxed_distance::RelaxedDistance;
use crate::solver_key::SolverKey;
use crate::state_store::StateStore;
use crate::thread_clock::ThreadClock;

// Per state, for the ladder only: expanded, with every child stored. Such a
// node's children are all in the table, so after a change of target it need
// not be expanded again. Chunked like the store; zeroed when a ladder starts.
const FLAG_SHIFT: usize = 14;
const OPEN_FLAG: u8 = 0; // not expanded, or expanded with a child left out
const COMPLETE_FLAG: u8 = 1; // expanded, every child stored
const TARGET_ONLY_FLAG: u8 = 2; // stored only as a possible target (store_pruned): never expanded

pub(super) struct WindowSearch {
    s: Arc<Shared>,
    room: Room,
    /// The state table's key, with this search's own layout table, emptied
    /// at the start of every window (a ladder keeps it across its rungs).
    key: SolverKey,
    store: StateStore,
    queue: BucketQueue,
    wide: Vec<u8>,
    compact: Vec<u8>,
    /// The key of the node being expanded.
    parent: Vec<u8>,
    goal: Vec<u8>,
    undo: Vec<ModelState>,
    goal_fish: Vec<(i32, i32, bool, bool)>,
    fish_to_goal: Vec<Option<Arc<RelaxedDistance>>>,
    goal_items: Vec<(i32, i32, bool)>,
    distance_cache: HashMap<(usize, i32, i32, bool), Arc<RelaxedDistance>>,

    /// The target has the atomic block played: every fish of the block is out.
    goal_past_block: bool,

    /// The per-window memory limit counts the states this window stored, not
    /// what the worker holds: its table keeps the capacity a bigger window grew
    /// it to, and charging that to every later window stopped each of them at
    /// its first check (corals at window 56, 2 GB).
    bytes_per_state: i64,

    complete: Vec<Option<Box<[u8]>>>,
    track_complete: bool,
    store_pruned: bool,

    /// How the last search ended.
    pub last_outcome: WindowOutcome,
    /// No path shorter than this exists, as far as the last search got.
    pub last_bound: i32,
    /// States the last search stored: the memory it needed.
    pub last_stored: i32,
}

fn set_flag(complete: &mut Vec<Option<Box<[u8]>>>, index: usize, value: u8) {
    let chunk = index >> FLAG_SHIFT;
    if chunk >= complete.len() {
        let size = (chunk + 1).max(complete.len() * 2);
        complete.resize_with(size, || None);
    }

    let flags = complete[chunk].get_or_insert_with(|| vec![0u8; 1 << FLAG_SHIFT].into_boxed_slice());
    flags[index & ((1 << FLAG_SHIFT) - 1)] = value;
}

fn flag(complete: &[Option<Box<[u8]>>], index: usize) -> u8 {
    let chunk = index >> FLAG_SHIFT;
    match complete.get(chunk) {
        Some(Some(flags)) => flags[index & ((1 << FLAG_SHIFT) - 1)],
        _ => OPEN_FLAG,
    }
}

fn oom<T>(r: Result<T, crate::state_store::OutOfMemory>) -> T {
    r.unwrap_or_else(|e| panic!("{e}"))
}

impl WindowSearch {
    pub fn new(shared: &Arc<Shared>) -> WindowSearch {
        let s = shared;
        let mut room = Room::new(s.level.clone()).expect("the level loaded once already");
        // Only the atomic block reads TouchDir (`AtomicBlock::try_play`).
        room.set_record_touches(s.block.is_some());
        // A copy shares the template's layout table; clearing it gives this
        // search a table of its own.
        let mut key = s.search_key.clone();
        key.clear();
        let key_size = key.compact_size();
        WindowSearch {
            room,
            key,
            store: StateStore::new(key_size),
            queue: BucketQueue::new(),
            wide: vec![0; s.reduction.state_key_size()],
            compact: vec![0; key_size],
            parent: vec![0; key_size],
            goal: vec![0; key_size],
            undo: vec![ModelState::default(); s.mobile.len()],
            goal_fish: vec![(0, 0, false, false); s.fish_models.len()],
            fish_to_goal: vec![None; s.fish_models.len()],
            goal_items: vec![(0, 0, false); s.item_models.len()],
            distance_cache: HashMap::new(),
            goal_past_block: false,
            // What one stored state costs this window: the store's fields and
            // key (13 + key bytes), its share of the bucket array (4-8) and of the
            // queue (a 4-byte entry per push, one to two pushes a state). The
            // layouts the key interned are charged on top (`memory_used`).
            bytes_per_state: key_size as i64 + 13 + 8 + 8,
            complete: Vec::new(),
            track_complete: false,
            store_pruned: false,
            last_outcome: WindowOutcome::NoShortcut,
            last_bound: 0,
            last_stored: 0,
            s: shared.clone(),
        }
    }

    /// Walls-only distances to a fish's target cell; windows often share a target, so they are kept.
    fn distance_to(&mut self, fish: usize, x: i32, y: i32, is_left: bool) -> Arc<RelaxedDistance> {
        if let Some(d) = self.distance_cache.get(&(fish, x, y, is_left)) {
            return d.clone();
        }

        if self.distance_cache.len() >= 4096 {
            self.distance_cache.clear();
        }

        let s = &*self.s;
        let d = Arc::new(RelaxedDistance::to_cell(&s.level, s.fish_models[fish], &s.walls, x, y, is_left));
        self.distance_cache.insert((fish, x, y, is_left), d.clone());
        d
    }

    /// A* from `from` to `to`, admitting only paths of at most `limit` moves.
    /// `stop` is polled every 4096 expansions, so a time limit also cuts a
    /// single long window short; a window cut short that way is `stopped`, not
    /// barren. Returns (a strictly shorter move string or `None`, nodes, stopped).
    pub fn search(
        &mut self,
        from: &RoomSnapshot,
        to: &RoomSnapshot,
        limit: i32,
        node_limit: i64,
        stop: Option<&dyn Fn() -> bool>,
    ) -> (Option<String>, i64, bool) {
        let mut nodes: i64 = 0;
        let began = ThreadClock::now();
        self.last_stored = 0;
        self.last_outcome = WindowOutcome::NoShortcut;
        self.last_bound = limit + 1;
        if limit < 0 {
            return (None, nodes, false);
        }

        // A fresh window: the layouts of the last one are not needed (the
        // target's key below is the first one interned).
        self.key.clear();
        self.set_target(to);

        self.room.restore_from(from);
        let start_h = self.heuristic();
        if start_h > limit {
            return (None, nodes, false); // provably unreachable inside the budget
        }

        self.store.clear();
        self.queue.clear();
        self.room.write_state_key_for(&mut self.wide, &self.s.mobile);
        self.key.encode(&self.wide, &mut self.compact);
        let (start, _) = oom(self.store.find_or_add(&self.compact));
        self.store.set_parent(start, -1);
        self.store.set_cost(start, 0);
        self.store.set_estimate(start, start_h as u16);
        self.store.set_move_code(start, 0);
        self.queue.push(start as u32, start_h);

        while let Some((node, f)) = self.queue.try_pop() {
            let node = node as usize;
            if f > limit {
                self.last_stored = self.store.count() as i32;
                return (None, nodes, false);
            }

            let g = self.store.cost(node) as i32;
            if g + self.store.estimate(node) as i32 != f {
                continue; // reached again more cheaply since it was queued
            }

            // Tested on popping, so the shortcut found is the shortest one.
            if self.store.key(node) == &self.goal[..] {
                self.last_stored = self.store.count() as i32;
                self.last_outcome = WindowOutcome::Shortcut;
                self.last_bound = g;
                return (Some(self.reconstruct(node)), nodes, false);
            }

            nodes += 1;
            if g < limit {
                self.expand(node, g, limit);
            }

            if nodes >= node_limit {
                // Popped in order of f: every path shorter than f is ruled out.
                self.last_stored = self.store.count() as i32;
                self.last_outcome = WindowOutcome::NodeLimit;
                self.last_bound = f;
                return (None, nodes, false);
            }

            if (nodes & 4095) == 0 {
                let s = &*self.s;
                let cut = if stop.is_some_and(|stop| stop()) {
                    Some(WindowOutcome::Stopped)
                } else if s.window_ticks != i64::MAX && ThreadClock::now() - began > s.window_ticks {
                    Some(WindowOutcome::WindowTimeLimit)
                } else if self.memory_used(self.bytes_per_state) > s.window_memory_limit {
                    Some(WindowOutcome::MemoryLimit)
                } else {
                    None
                };
                if let Some(why) = cut {
                    // As at the node limit, every path shorter than f is ruled out.
                    self.last_stored = self.store.count() as i32;
                    self.last_outcome = why;
                    self.last_bound = f;
                    return (None, nodes, why == WindowOutcome::Stopped);
                }
            }
        }

        self.last_stored = self.store.count() as i32;
        (None, nodes, false)
    }

    /// Makes `to` the target: its key, and where each fish and item has to be.
    fn set_target(&mut self, to: &RoomSnapshot) {
        self.room.restore_from(to);
        self.room.write_state_key_for(&mut self.wide, &self.s.mobile);
        self.key.encode(&self.wide, &mut self.goal);
        let s = self.s.clone();
        for i in 0..s.fish_models.len() {
            let m = *self.room.state(s.fish_models[i]);
            self.goal_fish[i] = (m.x as i32, m.y as i32, m.is_left, m.is_out);
            self.fish_to_goal[i] =
                if matches!(s.heuristic, WindowHeuristic::Walls | WindowHeuristic::WallsAndItems) && !m.is_out {
                    Some(self.distance_to(i, m.x as i32, m.y as i32, m.is_left))
                } else {
                    None
                };
        }

        for i in 0..s.item_models.len() {
            let m = self.room.state(s.item_models[i]);
            // Stored already clamped to where the item is wholly in the room (see
            // item_bound); twins share their marks, so also their clamp.
            let (max_x, max_y) = s.item_max[i];
            self.goal_items[i] = ((m.x as i32).clamp(0, max_x), (m.y as i32).clamp(0, max_y), m.is_out);
        }

        self.goal_past_block = s
            .is_block_fish
            .as_ref()
            .is_some_and(|block_fish| (0..block_fish.len()).all(|i| !block_fish[i] || self.goal_fish[i].3));
    }

    /// The block is still to come on the way to the target: the target has it
    /// played and no fish of it has left yet. (One fish out, the other in, is a
    /// room the block never leaves, and never reached: only the block moves them.)
    fn before_block(&self) -> bool {
        if !self.goal_past_block {
            return false;
        }

        let block_fish = self.s.is_block_fish.as_ref().unwrap();
        for i in 0..block_fish.len() {
            if block_fish[i] && !self.room.state(self.s.fish_models[i]).is_out {
                return true;
            }
        }

        false
    }

    /// The bound's estimate of the moves from `from` to `to`, for tests.
    pub fn estimate(&mut self, from: &RoomSnapshot, to: &RoomSnapshot) -> i32 {
        self.set_target(to);
        self.room.restore_from(from);
        self.heuristic()
    }

    // ---------------------------------------------------------------- ladder --

    /// One start, a ladder of targets further and further along the solution:
    /// the window `[i, i + W]`, then `[i, i + W + grow]`... on ONE state table.
    /// The costs from the start do not depend on the target, so the table is
    /// kept. Each rung re-scores every stored state against the new target and
    /// queues the ones within its limit. A node expanded with every child stored
    /// is not expanded again. The result of each rung is that of a fresh search.
    /// The ladder stops at the first shortcut or limit; its per-window limits
    /// apply to the whole ladder.
    pub fn ladder(
        &mut self,
        from: &RoomSnapshot,
        targets: &[&RoomSnapshot],
        limits: &[i32],
        node_limit: i64,
        store_pruned: bool,
    ) -> Vec<LadderRung> {
        let mut rungs = Vec::with_capacity(targets.len());
        let began = ThreadClock::now();
        let mut ladder_nodes: i64 = 0;
        self.track_complete = true;
        self.store_pruned = store_pruned;

        self.key.clear();
        self.store.clear();
        self.queue.clear();
        for flags in self.complete.iter_mut().flatten() {
            flags.fill(0);
        }

        self.room.restore_from(from);
        self.room.write_state_key_for(&mut self.wide, &self.s.mobile);
        self.key.encode(&self.wide, &mut self.compact);
        let (start, _) = oom(self.store.find_or_add(&self.compact));
        self.store.set_parent(start, -1);
        self.store.set_cost(start, 0);
        self.store.set_move_code(start, 0);

        for r in 0..targets.len() {
            let rung_began = ThreadClock::now();
            let limit = limits[r];
            self.set_target(targets[r]);
            self.queue.clear();

            // Re-score the table against this target.
            let count = self.store.count();
            for idx in 0..count {
                self.key.decode(self.store.key(idx), &mut self.wide);
                self.room.restore_mobile(&self.wide, &self.s.mobile);
                let h = self.heuristic();
                let g = self.store.cost(idx) as i32;
                self.store.set_estimate(idx, h.min(u16::MAX as i32) as u16);
                if g + h <= limit {
                    self.queue.push(idx as u32, g + h);
                }
            }

            let mut rung = self.run_rung(limit, node_limit, began, &mut ladder_nodes);
            rung.rescored = count as i64;
            rung.seconds = (ThreadClock::now() - rung_began) as f64 / 1e7;
            let outcome = rung.outcome;
            rungs.push(rung);
            if outcome != WindowOutcome::NoShortcut {
                break;
            }
        }

        self.track_complete = false;
        self.store_pruned = false;
        self.last_stored = self.store.count() as i32;
        rungs
    }

    /// The ladder's pop loop for one rung: `search`'s, plus the skip of complete nodes.
    fn run_rung(&mut self, limit: i32, node_limit: i64, began: i64, ladder_nodes: &mut i64) -> LadderRung {
        let mut expanded: i64 = 0;
        let mut skipped: i64 = 0;
        let done =
            |this: &Self, outcome: WindowOutcome, bound: i32, shortcut: Option<String>, expanded: i64, skipped: i64| {
                LadderRung {
                    window: limit + 1,
                    outcome,
                    bound,
                    shortcut,
                    expanded,
                    skipped,
                    rescored: 0,
                    stored: this.store.count() as i32,
                    seconds: 0.0,
                }
            };

        while let Some((node, f)) = self.queue.try_pop() {
            let node = node as usize;
            if f > limit {
                return done(self, WindowOutcome::NoShortcut, limit + 1, None, expanded, skipped);
            }

            let g = self.store.cost(node) as i32;
            if g + self.store.estimate(node) as i32 != f {
                continue;
            }

            if self.store.key(node) == &self.goal[..] {
                let path = self.reconstruct(node);
                return done(self, WindowOutcome::Shortcut, g, Some(path), expanded, skipped);
            }

            if flag(&self.complete, node) != OPEN_FLAG {
                // Complete: its children are stored, and were queued by the re-score.
                // Target-only: not the target, and never expanded.
                skipped += 1;
                continue;
            }

            expanded += 1;
            *ladder_nodes += 1;
            if g < limit {
                self.expand(node, g, limit);
            }

            if *ladder_nodes >= node_limit {
                return done(self, WindowOutcome::NodeLimit, f, None, expanded, skipped);
            }

            if (expanded & 4095) == 0 {
                let s = &*self.s;
                let cut = if s.window_ticks != i64::MAX && ThreadClock::now() - began > s.window_ticks {
                    Some(WindowOutcome::WindowTimeLimit)
                } else if self.memory_used(self.bytes_per_state + 1) > s.window_memory_limit {
                    Some(WindowOutcome::MemoryLimit)
                } else {
                    None
                };
                if let Some(why) = cut {
                    return done(self, why, f, None, expanded, skipped);
                }
            }
        }

        done(self, WindowOutcome::NoShortcut, limit + 1, None, expanded, skipped)
    }

    fn expand(&mut self, node: usize, g: i32, limit: i32) {
        let s = &*self.s;
        let mobile = &s.mobile[..];
        self.parent.copy_from_slice(self.store.key(node));
        self.key.decode(&self.parent, &mut self.wide);
        self.room.restore_mobile(&self.wide, mobile);
        self.room.save_mobile(&mut self.undo, mobile);

        // The atomic block, as one more move, where it is still to come. Before it,
        // a fish's facing matters for the touch that starts it, so the turn
        // that is otherwise kept only as the last move is kept as any other.
        let before_block = self.before_block();
        let move_count = if before_block { (s.token_index + 1) as usize } else { s.symbols.len() };

        // The reversal rules of the module docs.
        let mut skip: i32 = -1;
        let mut goal_only: i32 = -1;
        let made = self.store.move_code(node);
        if s.skip_reversals && (made & MOVE_SYMBOL) as i32 != s.token_index {
            let opposite = ((made & MOVE_SYMBOL) ^ 1) as i32;
            if (made & MADE_BY_TURN) != 0 || ((made & MADE_BY_FISH_STEP) != 0 && (made & 2) == 0) {
                skip = opposite; // up/down are indices 0 and 1 of each fish's four
            } else if (made & MADE_BY_FISH_STEP) != 0 && !before_block {
                goal_only = opposite;
            }
        }

        let mut restore_needed = false;
        let mut pruned = false; // a child left out for this target or limit (the ladder re-expands such a node)
        for sym in 0..move_count {
            let token = sym as i32 == s.token_index;
            if sym as i32 == skip || (!token && s.allowed.as_ref().is_some_and(|a| !a[sym])) {
                continue;
            }

            if restore_needed {
                self.room.restore_mobile_from(&self.undo, mobile);
            }

            restore_needed = true;
            let moved = if token {
                let undo = &self.undo;
                s.block.as_ref().unwrap().try_play(
                    &mut self.room,
                    s.block_pusher.as_ref().unwrap(),
                    &mut |room: &mut Room| room.restore_mobile_from(undo, mobile),
                )
            } else {
                self.room.apply_move(s.symbols[sym])
            };
            if !moved {
                continue;
            }

            if let Err(message) = s.reduction.throw_if_frozen_moved(&self.room) {
                panic!("{message}");
            }

            // A fish death is irreversible and every fish goal requires alive, so
            // no state past one can ever match a target on a winning path.
            if !self.room.is_solvable() {
                continue;
            }

            let h = self.heuristic();
            let over_limit = g + 1 + h > limit;
            if over_limit && !self.store_pruned {
                pruned = true;
                continue;
            }

            // A fast move changes the moving fish alone: the parent's key with
            // that one slot rewritten (solver/docs/046).
            let patched = !token
                && self.room.last_move_was_fast()
                && s.fish_slot[sym].is_some_and(|n| {
                    self.compact.copy_from_slice(&self.parent);
                    self.key.patch_model(self.room.models(), n, &mut self.compact)
                });
            if !patched {
                self.key.encode_models(self.room.models(), &mut self.compact);
            }

            // Neither fish can move again, or the turn kept only for the
            // last move: worth keeping only as the target itself.
            let target_only = (sym as i32 == goal_only || self.room.cannot_move()) && self.compact != self.goal;
            if target_only && !self.store_pruned {
                pruned = true;
                continue;
            }

            // From here on, with store_pruned (the ladder's second variant), a child
            // over the limit or kept only as a target is stored but not queued: a
            // later rung re-scores it, so this node needs no second expansion.
            let (child, added) = oom(self.store.find_or_add(&self.compact));
            if !added && g + 1 >= self.store.cost(child) as i32 {
                if self.store_pruned && !target_only && flag(&self.complete, child) == TARGET_ONLY_FLAG {
                    // A state kept only as a target, now also reached by an ordinary
                    // move: it may be expanded. Every path is a real one, so this only
                    // gives the search routes the target-only rule had spared it.
                    set_flag(&mut self.complete, child, OPEN_FLAG);
                    let fc = self.store.cost(child) as i32 + self.store.estimate(child) as i32;
                    if fc <= limit {
                        self.queue.push(child as u32, fc);
                    }
                }

                continue;
            }

            if self.track_complete {
                // Reached more cheaply: its children's costs (and its own
                // reversal rule, from the move byte) change, so it is expanded again.
                set_flag(&mut self.complete, child, if target_only { TARGET_ONLY_FLAG } else { OPEN_FLAG });
            }

            self.store.set_parent(child, node as i32);
            self.store.set_cost(child, (g + 1) as u16);
            self.store.set_estimate(child, h.min(u16::MAX as i32) as u16);
            let how = if token || !self.room.last_move_was_fast() {
                0
            } else if self.room.last_move_was_turn() {
                MADE_BY_TURN
            } else {
                MADE_BY_FISH_STEP
            };
            self.store.set_move_code(child, sym as u8 | how);
            if !over_limit && !target_only {
                self.queue.push(child as u32, g + 1 + h);
            }
        }

        if self.track_complete {
            set_flag(&mut self.complete, node, if pruned { OPEN_FLAG } else { COMPLETE_FLAG });
        }
    }

    /// What this window's states hold, by the per-state estimate, plus the
    /// item layouts its key interned for them.
    fn memory_used(&self, bytes_per_state: i64) -> i64 {
        self.store.count() as i64 * bytes_per_state + self.key.layout_bytes()
    }

    /// A lower bound on the moves still needed to reach the target state.
    ///
    /// Every accepted move steps exactly one fish by at most one cell (a turn
    /// steps none), so the summed distance of the fish to their target cells can
    /// never overestimate; a turn is added where the fish provably needs one.
    /// A fish that is out in the target is measured to the nearest exit (review C5).
    fn heuristic(&self) -> i32 {
        if self.s.heuristic == WindowHeuristic::None {
            return 0;
        }

        // Before the atomic block: it is one move more, and moves its own fish
        // and items as far as it likes, so they claim nothing; every other move
        // still has to be made besides it.
        let before_block = self.before_block();
        let fish = self.fish_bound(before_block);
        if fish >= IMPOSSIBLE {
            return fish;
        }

        let h = if self.s.heuristic != WindowHeuristic::WallsAndItems {
            fish
        } else {
            fish.max(self.item_bound(before_block))
        };
        if before_block { h + 1 } else { h }
    }

    /// The item furthest from any target it may take: |dx| + the rise, each a pushed move.
    fn item_bound(&self, before_block: bool) -> i32 {
        let s = &*self.s;
        let mut worst = 0;
        for i in 0..s.item_models.len() {
            if before_block && s.is_block_item[i] {
                continue;
            }

            let m = self.room.state(s.item_models[i]);
            // Only the way inside the room costs moves: an item that touches the
            // border slides out over it for free (going out), so both ends are
            // clamped to where it is wholly in (the goals were clamped when set).
            let (max_x, max_y) = s.item_max[i];
            let x0 = (m.x as i32).clamp(0, max_x);
            let y0 = (m.y as i32).clamp(0, max_y);
            let mut best = IMPOSSIBLE;
            for &t in s.item_twins[i].iter() {
                let (x1, y1, g_out) = self.goal_items[t];
                let d = if m.is_out || g_out {
                    // Gone for good if out now; if it has to leave, no bound is claimed.
                    if m.is_out && !g_out { IMPOSSIBLE } else { 0 }
                } else {
                    (x1 - x0).abs() + (y0 - y1).max(0)
                };

                best = best.min(d);
                if best <= worst {
                    break; // this item can no longer raise the maximum
                }
            }

            worst = worst.max(best);
        }

        worst
    }

    /// The fish's moves still needed, summed: each move moves one fish.
    fn fish_bound(&self, before_block: bool) -> i32 {
        let s = &*self.s;
        let mut total = 0;
        for i in 0..s.fish_models.len() {
            if before_block && s.is_block_fish.as_ref().unwrap()[i] {
                continue;
            }

            let (x, y, is_left) = self.room.position(s.fish_models[i]);
            let (gx, gy, g_left, g_out) = self.goal_fish[i];
            let is_out = self.room.state(s.fish_models[i]).is_out;

            if is_out || g_out {
                if is_out && g_out {
                    continue;
                }

                if is_out {
                    return IMPOSSIBLE; // out now but not in the target
                }

                if s.heuristic != WindowHeuristic::Manhattan && s.fish_leave_anywhere {
                    continue; // it may leave through a plug, anywhere
                }

                let Some(exit) = &s.exit_distance[i] else {
                    return IMPOSSIBLE; // a fish that never leaves
                };

                let d = exit.at(x, y, is_left);
                if d >= RelaxedDistance::UNREACHABLE {
                    return IMPOSSIBLE;
                }

                total += d;
                continue;
            }

            if let Some(to_goal) = &self.fish_to_goal[i] {
                // Unreachable only where the shape does not fit the walls-only
                // room: a fish partly over the border, or a target there. It
                // claims nothing.
                let d = to_goal.at(x, y, is_left);
                if d < RelaxedDistance::UNREACHABLE {
                    total += d;
                }

                continue;
            }

            let dx = gx - x;
            let dy = gy - y;
            total += dx.abs() + dy.abs();

            if (dx < 0 && !is_left) || (dx > 0 && is_left) || (dx == 0 && is_left != g_left) {
                total += 1;
            }
        }

        total
    }

    fn reconstruct(&self, node: usize) -> String {
        let s = &*self.s;
        let mut path: Vec<char> = Vec::new();
        let mut i = node;
        while self.store.parent(i) >= 0 {
            let m = (self.store.move_code(i) & MOVE_SYMBOL) as i32;
            path.push(if m == s.token_index { s.block.as_ref().unwrap().token } else { s.symbols[m as usize] });
            i = self.store.parent(i) as usize;
        }

        path.iter().rev().collect()
    }
}
