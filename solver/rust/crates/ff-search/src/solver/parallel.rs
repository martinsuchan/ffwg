//! Port of `Solver.Parallel.cs`: parallel expansion (review P4), pipelined.
//!
//! Each batch of up to 2048 nodes popped from the same f bucket is expanded in
//! two phases:
//!
//!  1. in parallel: every worker restores its nodes into its own Room and
//!     simulates their successors, producing for each one its compact key, the
//!     key's hash, the move and the estimate - from a copy of the batch's keys
//!     and moves, never touching the state store;
//!  2. serially, in batch order: each node's stale test and goal test, then its
//!     successors merged into the store and queue exactly as the serial loop
//!     would.
//!
//! At weight 1 this reproduces the serial search exactly (same expansions,
//! counts and answer): phase 2 runs in pop order whatever the batch
//! boundaries, and a node's stale test is made when phase 2 reaches it, as the
//! serial loop makes it on popping. (C# also drops stale nodes while gathering,
//! which is the same except in a node made stale and then fresh again in
//! between.)
//!
//! **Pipelined** (Rust only, solver/docs/045): while phase 2 merges batch k on
//! the calling thread, the pool already simulates batch k+1, gathered from the
//! entries the bucket held before batch k's children were added. Phase 2 is
//! the serial bottleneck; overlapping it with phase 1 hides phase 1 almost
//! entirely. Only at weight 1 (above it a child may land below the current
//! bucket, and batch k+1 must then wait) and with at least two threads. Phase
//! 1 still uses all `threads` workers: measured, leaving a core to phase 2
//! was slower (4 threads 0.95x, against 1.16x with all of them).
//! Phase 2 prefetches the store a few children ahead (hashes are known).
//!
//! Workers come from a rayon pool of `threads` threads, built once per thread
//! count; each takes runs of 16 batch slots from a shared counter, so a run
//! keeps its stuck-verdict front warm. Phase 1 writes its per-slot results
//! through raw pointers ([`Outputs`]): a slot is claimed by exactly one worker
//! (the counter hands each run out once), which is the same disjointness the C#
//! arrays rely on.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use ff_physics::{ModelState, Room};
use rayon::prelude::*;

use super::{Open, SolveOptions, SolveResult, Solver, move_code, reversal_of};
use crate::exit_heuristic::ExitHeuristic;
use crate::level_reduction::LevelReduction;
use crate::relaxed_distance::RelaxedDistance;
use crate::solver_key::SolverKey;
use crate::state_store::{OutOfMemory, StateStore};
use crate::stuck_detector::{Probe, StuckDetector, Verdict};

const BATCH_SIZE: usize = 2048;

/// Contiguous batch slots a worker takes at a time in phase 1.
const RUN_LENGTH: usize = 16;

/// How many children ahead phase 2 prefetches a bucket slot, and a chain head.
const PREFETCH_BUCKET: usize = 16;
const PREFETCH_CHAIN: usize = 8;

struct Worker {
    room: Room,
    key: Vec<u8>,
    wide: Vec<u8>,
    undo: Vec<ModelState>,
    stuck: Probe,
}

/// Phase 1's result for one batch slot.
#[derive(Clone, Copy, Default)]
struct SlotOut {
    solved: bool,
    children: u32,
    generated: u32,
}

/// Phase 1's result for one generated successor.
#[derive(Clone, Copy, Default)]
struct ChildOut {
    hash: u32,
    guide: u16,
    plain: u16,
    symbol: u8,
    dead: bool,
    finished: bool,
}

/// One batch: its nodes with a copy of what phase 1 reads from the store, and
/// phase 1's results. Two of them alternate when pipelined.
#[derive(Default)]
struct Batch {
    count: usize,
    nodes: Vec<Open>,
    /// The nodes' compact keys, copied at gathering.
    keys: Vec<u8>,
    /// The symbol not worth trying from each node, or -1 (`Solver::reversal`).
    reversal: Vec<i32>,
    slots: Vec<SlotOut>,
    children: Vec<ChildOut>,
    child_keys: Vec<u8>,
}

/// The parallel loop's state, kept across solves (C# fields of `Solver.Parallel.cs`).
#[derive(Default)]
pub(super) struct Parallel {
    workers: Vec<Worker>,
    pool: Option<Arc<rayon::ThreadPool>>,
    batches: [Batch; 2],
    /// Phase 2's children in merge order (indices into `children`), for prefetching ahead.
    order: Vec<u32>,
}

impl Parallel {
    pub(super) fn reset_probes(&mut self) {
        for worker in &mut self.workers {
            worker.stuck.reset();
        }
    }
}

/// What phase 1 reads, shared by every worker: the solver's own parts, cloned
/// once per solve so phase 2 can keep `&mut Solver` while phase 1 runs.
struct Shared {
    codec: SolverKey,
    heuristic: ExitHeuristic,
    reduction: LevelReduction,
    stuck: Arc<StuckDetector>,
    symbols: Vec<char>,
    mobile: Vec<usize>,
    stuck_distances: bool,
    /// Per move symbol, the key slot of the fish it moves (four symbols per
    /// fish, Solver::new checks the layout).
    fish_slot: Vec<Option<usize>>,
}

/// How phase 1 undoes a child's move before trying the next symbol.
#[derive(Clone, Copy)]
enum Undo {
    Nothing,
    Fish(usize),
    Mobile,
}

/// Raw views of one batch's per-slot result arrays, for phase 1's workers.
struct Outputs {
    slots: *mut SlotOut,
    children: *mut ChildOut,
    keys: *mut u8,
    per_slot: usize,
    key_size: usize,
    len: usize,
}

// SAFETY: workers only touch the slots they claimed (see `Outputs::slot`).
unsafe impl Send for Outputs {}
// SAFETY: as above.
unsafe impl Sync for Outputs {}

impl Outputs {
    /// One slot's results.
    ///
    /// # Safety
    /// `slot < len`, and no other live reference to this slot's results exists:
    /// each slot is handed to exactly one worker by the run counter.
    #[allow(clippy::mut_from_ref)]
    unsafe fn slot(&self, slot: usize) -> (&mut SlotOut, &mut [ChildOut], &mut [u8]) {
        debug_assert!(slot < self.len);
        // SAFETY: in bounds (slot < len and the arrays hold len slots), and
        // exclusive by the caller's contract.
        unsafe {
            (
                &mut *self.slots.add(slot),
                std::slice::from_raw_parts_mut(self.children.add(slot * self.per_slot), self.per_slot),
                std::slice::from_raw_parts_mut(
                    self.keys.add(slot * self.per_slot * self.key_size),
                    self.per_slot * self.key_size,
                ),
            )
        }
    }
}

/// How a merge ended: on through the batch, or the search is over.
enum Merged {
    Continue,
    Done(Result<SolveResult, OutOfMemory>),
}

impl Solver {
    pub(super) fn solve_parallel(
        &mut self,
        options: &SolveOptions,
        stopwatch: Instant,
    ) -> Result<SolveResult, OutOfMemory> {
        let threads = options.threads.max(1) as usize;
        self.prepare_workers(threads)?;

        let shared = Shared {
            codec: self.codec.clone(),
            heuristic: self.heuristic.clone(),
            reduction: self.reduction.clone(),
            stuck: Arc::clone(&self.stuck),
            symbols: self.symbols.clone(),
            mobile: self.mobile.clone(),
            stuck_distances: self.stuck_distances,
            fish_slot: (0..self.symbols.len())
                .map(|s| {
                    let fish = self.room.level().units[s / 4].model;
                    self.mobile.iter().position(|&m| m == fish)
                })
                .collect(),
        };
        let mut workers = std::mem::take(&mut self.parallel.workers);
        let mut batches = std::mem::take(&mut self.parallel.batches);
        let pool = Arc::clone(self.parallel.pool.as_ref().expect("prepare_workers built the pool"));

        let result = self.parallel_loop(options, stopwatch, threads, &shared, &mut workers, &mut batches, &pool);

        self.parallel.workers = workers;
        self.parallel.batches = batches;
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn parallel_loop(
        &mut self,
        options: &SolveOptions,
        stopwatch: Instant,
        threads: usize,
        shared: &Shared,
        workers: &mut [Worker],
        batches: &mut [Batch; 2],
        pool: &rayon::ThreadPool,
    ) -> Result<SolveResult, OutOfMemory> {
        let pipelined = threads > 1 && options.weight <= 1.0;
        // Phase 1 takes every worker even when pipelined (measured: faster than
        // leaving a core to phase 2, which mostly waits on memory).
        let phase_one_threads = threads;

        let mut expanded: i64 = 0;
        let mut generated: i64 = 1;
        let mut deepest_f = 0;
        let mut next_report = options.progress_seconds;

        let [first_batch, second_batch] = batches;
        let (mut current, mut next) = (first_batch, second_batch);

        while let Some((first, f)) = self.queue.try_pop() {
            self.gather(current, f, Some(first));

            if f > deepest_f {
                deepest_f = f;
                self.layers.push((f, expanded));
            }

            let stuck_active = self.stuck_active;
            run_phase_one(pool, shared, workers, current, phase_one_threads, stuck_active);

            loop {
                self.stuck.trim_if_full();

                // The bucket's next entries, as they stand before this batch's
                // children join it: phase 1 simulates them meanwhile.
                let overlap = pipelined && {
                    self.gather(next, f, None);
                    next.count > 0
                };

                let merged = if overlap {
                    let stuck_active = self.stuck_active;
                    let mut merged = Merged::Continue;
                    let next_batch = &mut *next;
                    let workers = &mut *workers;
                    pool.in_place_scope(|scope| {
                        scope.spawn(move |_| {
                            run_phase_one(pool, shared, workers, next_batch, phase_one_threads, stuck_active);
                        });
                        merged = self.merge(
                            current,
                            f,
                            options,
                            stopwatch,
                            &mut expanded,
                            &mut generated,
                            deepest_f,
                            &mut next_report,
                        );
                    });
                    merged
                } else {
                    self.merge(
                        current,
                        f,
                        options,
                        stopwatch,
                        &mut expanded,
                        &mut generated,
                        deepest_f,
                        &mut next_report,
                    )
                };

                if let Merged::Done(result) = merged {
                    return result;
                }

                if let Some(limit) = options.time_limit
                    && stopwatch.elapsed() > limit
                {
                    return Ok(self.abandoned("time limit reached", expanded, generated, deepest_f, stopwatch));
                }

                if !overlap {
                    break;
                }

                std::mem::swap(&mut current, &mut next);
            }
        }

        Ok(SolveResult::new(
            None,
            options.weight <= 1.0,
            "exhausted: no solution exists",
            expanded,
            generated,
            self.store.count(),
            self.proven_bound(deepest_f),
            stopwatch.elapsed(),
        ))
    }

    /// Fills `batch` with up to [`BATCH_SIZE`] entries of bucket `f` (starting
    /// with `first`, if given), copying each node's key and reversal symbol, so
    /// that phase 1 never reads the store. Stale entries are kept: phase 2
    /// tests them when it reaches them.
    fn gather(&mut self, batch: &mut Batch, f: i32, first: Option<Open>) {
        let key_size = self.codec.compact_size();
        let mut count = 0;
        let mut node = first.or_else(|| self.queue.try_pop_from(f));
        while let Some(n) = node {
            let index = n.index();
            batch.nodes[count] = n;
            batch.keys[count * key_size..(count + 1) * key_size].copy_from_slice(self.store.key(index));
            batch.reversal[count] = if self.skip_reversals { reversal_of(self.latest.of(n).1) } else { -1 };
            count += 1;
            node = if count < BATCH_SIZE { self.queue.try_pop_from(f) } else { None };
        }

        batch.count = count;
    }

    /// Phase 2 for one batch: in batch order, each node's stale and goal tests
    /// and its children merged into the store and queue, as the serial loop
    /// does them.
    #[allow(clippy::too_many_arguments)]
    fn merge(
        &mut self,
        batch: &Batch,
        f: i32,
        options: &SolveOptions,
        stopwatch: Instant,
        expanded: &mut i64,
        generated: &mut i64,
        deepest_f: i32,
        next_report: &mut f64,
    ) -> Merged {
        let key_size = self.codec.compact_size();
        let per_slot = self.symbols.len();
        let count = batch.count;

        // Merge order of every child, so the store can be prefetched a few
        // children ahead: the bucket slot first, then (once it has arrived)
        // the chain's first record.
        let mut order = std::mem::take(&mut self.parallel.order);
        order.clear();
        for slot in 0..count {
            let base = (slot * per_slot) as u32;
            for c in 0..batch.slots[slot].children {
                order.push(base + c);
            }
        }

        for &o in order.iter().take(PREFETCH_BUCKET) {
            self.store.prefetch_bucket(batch.children[o as usize].hash);
        }
        for &o in order.iter().take(PREFETCH_CHAIN) {
            self.store.prefetch_chain(batch.children[o as usize].hash);
        }

        let result = self.merge_children(
            batch,
            &order,
            f,
            options,
            stopwatch,
            expanded,
            generated,
            deepest_f,
            next_report,
            key_size,
            per_slot,
        );
        self.parallel.order = order;
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn merge_children(
        &mut self,
        batch: &Batch,
        order: &[u32],
        f: i32,
        options: &SolveOptions,
        stopwatch: Instant,
        expanded: &mut i64,
        generated: &mut i64,
        deepest_f: i32,
        next_report: &mut f64,
        key_size: usize,
        per_slot: usize,
    ) -> Merged {
        let mut position = 0usize;
        for slot in 0..batch.count {
            let node = batch.nodes[slot];
            let parent = node.index();
            let g = self.store.cost(parent) as i32;
            let (parent_h, _) = self.latest.of(node);
            let out = batch.slots[slot];
            // This slot's first child in `order`, whether or not it is merged.
            let first = position;
            position += out.children as usize;

            // A state reached again more cheaply is updated in place and queued
            // again; the older, dearer queue entry is now stale.
            if self.priority(g, parent_h as i32) != f {
                continue;
            }

            if out.solved {
                return Merged::Done(Ok(SolveResult::new(
                    Some(self.reconstruct(parent)),
                    options.weight <= 1.0,
                    "solved",
                    *expanded,
                    *generated,
                    self.store.count(),
                    self.proven_bound(f),
                    stopwatch.elapsed(),
                )));
            }

            *expanded += 1;
            *generated += out.generated as i64;

            if g + 1 > u16::MAX as i32 {
                panic!("path longer than 65,535 moves - the state store keeps costs in 16 bits");
            }

            let base = slot * per_slot;
            let parent_estimate = parent_h as i32;

            for c in 0..out.children as usize {
                let o = base + c;
                let child = batch.children[o];

                if let Some(&p) = order.get(first + c + PREFETCH_BUCKET) {
                    self.store.prefetch_bucket(batch.children[p as usize].hash);
                }
                if let Some(&p) = order.get(first + c + PREFETCH_CHAIN) {
                    self.store.prefetch_chain(batch.children[p as usize].hash);
                }

                // Phase 1 computed the estimate with and without the
                // stuck-item rule; the choice is made here, in serial order,
                // so a probation ending mid-batch takes effect exactly where
                // the serial loop's would.
                let mut h = child.plain as i32;
                if !child.finished {
                    if self.stuck_active {
                        if child.dead {
                            self.count_stuck_prune(*expanded);
                            continue;
                        }

                        if child.guide as i32 > h {
                            self.stuck_raised += 1;
                            h = child.guide as i32;
                        }
                    }

                    // Pathmax, as in the serial loop.
                    h = h.max(parent_estimate - 1);
                }

                let guide = h.min(u16::MAX as i32) as u16;

                let key = &batch.child_keys[o * key_size..(o + 1) * key_size];
                let (index, added) = match self.store.find_or_add_hashed(key, child.hash) {
                    Ok(found) => found,
                    Err(e) => return Merged::Done(Err(e)),
                };
                if !added && g + 1 >= self.store.cost(index) as i32 {
                    continue;
                }

                self.store.set_parent(index, parent as i32);
                self.store.set_cost(index, (g + 1) as u16);
                if !added {
                    self.latest.update(index, guide, child.symbol);
                }

                let priority = self.priority(g + 1, guide as i32);
                self.queue.push(Open { index: index as u32, h: guide, mv: child.symbol }, priority);
            }

            self.report_progress(options, stopwatch, *expanded, f, next_report);
            self.end_stuck_probation(*expanded);

            if *expanded >= options.max_nodes {
                return Merged::Done(Ok(self.abandoned(
                    "node limit reached",
                    *expanded,
                    *generated,
                    deepest_f,
                    stopwatch,
                )));
            }

            if (*expanded & 0xFFF) == 0
                && let Some(status) = self.memory_stop(*expanded, *generated, deepest_f)
            {
                return Merged::Done(Ok(self.abandoned(&status, *expanded, *generated, deepest_f, stopwatch)));
            }
        }

        Merged::Continue
    }

    fn prepare_workers(&mut self, threads: usize) -> Result<(), OutOfMemory> {
        if self.parallel.workers.len() != threads || self.parallel.pool.is_none() {
            let mut workers = Vec::with_capacity(threads);
            for _ in 0..threads {
                // The level already built a room once (Solver::new), so this cannot fail.
                let mut room = Room::new(Arc::clone(self.room.level_arc())).expect("a room for a worker");
                room.set_record_touches(self.room.record_touches());
                workers.push(Worker {
                    room,
                    key: vec![0; self.key.len()],
                    wide: vec![0; self.wide.len()],
                    undo: vec![ModelState::default(); self.mobile.len()],
                    stuck: self.stuck.new_probe(),
                });
            }

            self.parallel.workers = workers;
            self.parallel.pool = Some(Arc::new(
                rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .thread_name(|i| format!("ffsolve-worker-{i}"))
                    .build()
                    .expect("a thread pool for parallel expansion"),
            ));
        }

        let key_size = self.codec.compact_size();
        for batch in &mut self.parallel.batches {
            if batch.nodes.len() < BATCH_SIZE {
                let children = BATCH_SIZE * self.symbols.len();
                batch.nodes = vec![Open::default(); BATCH_SIZE];
                batch.keys = vec![0; BATCH_SIZE * key_size];
                batch.reversal = vec![-1; BATCH_SIZE];
                batch.slots = vec![SlotOut::default(); BATCH_SIZE];
                batch.children = vec![ChildOut::default(); children];
                let mut keys = Vec::new();
                keys.try_reserve_exact(children * key_size)?;
                keys.resize(children * key_size, 0);
                batch.child_keys = keys;
            }
        }

        Ok(())
    }
}

/// Phase 1 for a whole batch, on up to `threads` workers of `pool`; on the
/// calling thread when one worker is enough.
fn run_phase_one(
    pool: &rayon::ThreadPool,
    shared: &Shared,
    workers: &mut [Worker],
    batch: &mut Batch,
    threads: usize,
    stuck_active: bool,
) {
    let count = batch.count;
    let outputs = Outputs {
        slots: batch.slots.as_mut_ptr(),
        children: batch.children.as_mut_ptr(),
        keys: batch.child_keys.as_mut_ptr(),
        per_slot: shared.symbols.len(),
        key_size: shared.codec.compact_size(),
        len: count.min(batch.slots.len()),
    };
    let nodes = Nodes { keys: &batch.keys, reversal: &batch.reversal, key_size: shared.codec.compact_size() };

    // Small batches (the first few f layers) are not worth waking threads for.
    let active = threads.min((count / 16).max(1));
    if active == 1 {
        let worker = &mut workers[0];
        for slot in 0..count {
            // SAFETY: a single thread, each slot once.
            let (slot_out, child_out, keys) = unsafe { outputs.slot(slot) };
            expand_into_batch(shared, &nodes, stuck_active, worker, slot, slot_out, child_out, keys);
        }

        return;
    }

    // Slots are handed out in small contiguous runs: neighbouring slots are
    // mostly siblings sharing an item layout, so a run keeps a worker's
    // stuck-verdict front warm, while a shared counter balances the load.
    let next = AtomicUsize::new(0);
    pool.install(|| {
        workers[..active].par_iter_mut().with_max_len(1).for_each(|worker| {
            loop {
                let start = next.fetch_add(RUN_LENGTH, Ordering::Relaxed);
                if start >= count {
                    break;
                }

                let end = (start + RUN_LENGTH).min(count);
                for slot in start..end {
                    // SAFETY: the counter hands out [start, end) to this worker only.
                    let (slot_out, child_out, keys) = unsafe { outputs.slot(slot) };
                    expand_into_batch(shared, &nodes, stuck_active, worker, slot, slot_out, child_out, keys);
                }
            }
        });
    });
}

/// The batch's inputs: each node's key and reversal symbol, copied at gathering.
struct Nodes<'a> {
    keys: &'a [u8],
    reversal: &'a [i32],
    key_size: usize,
}

/// Phase 1 for one batch slot: the serial loop's per-node work, minus every
/// write to shared state.
#[allow(clippy::too_many_arguments)]
fn expand_into_batch(
    cx: &Shared,
    nodes: &Nodes<'_>,
    stuck: bool,
    w: &mut Worker,
    slot: usize,
    slot_out: &mut SlotOut,
    child_out: &mut [ChildOut],
    keys: &mut [u8],
) {
    let parent_key = &nodes.keys[slot * nodes.key_size..(slot + 1) * nodes.key_size];
    cx.codec.decode(parent_key, &mut w.wide);
    w.room.restore_mobile(&w.wide, &cx.mobile);

    slot_out.children = 0;
    slot_out.generated = 0;
    slot_out.solved = w.room.is_solved();
    if slot_out.solved {
        return;
    }

    let key_size = cx.codec.compact_size();
    let mut children = 0usize;
    let mut generated = 0u32;
    // What undoes the previous move: nothing yet; the fish alone after its
    // fast move (`Room::restore_fish_from`); else every mobile model.
    let mut undo = Undo::Nothing;
    w.room.save_mobile(&mut w.undo, &cx.mobile);
    let parent_verdict = if stuck { Some(cx.stuck.layout_verdict(&w.room, &w.wide, &mut w.stuck)) } else { None };

    let reversal = nodes.reversal[slot];
    for s in 0..cx.symbols.len() {
        if s as i32 == reversal {
            continue;
        }

        match undo {
            Undo::Nothing => {}
            Undo::Fish(n) => w.room.restore_fish_from(&w.undo, &cx.mobile, n),
            Undo::Mobile => w.room.restore_mobile_from(&w.undo, &cx.mobile),
        }

        undo = Undo::Mobile;
        if !w.room.apply_move(cx.symbols[s]) {
            continue;
        }

        if w.room.last_move_was_fast()
            && let Some(n) = cx.fish_slot[s]
        {
            undo = Undo::Fish(n);
        }

        if let Err(message) = cx.reduction.throw_if_frozen_moved(&w.room) {
            panic!("{message}");
        }

        generated += 1;

        // is_dead_end, on this worker's room: a finished room bypasses it.
        let h;
        let finished = w.room.is_solved();
        if finished {
            h = 0;
        } else {
            if !w.room.is_solvable() || w.room.cannot_move() {
                continue;
            }

            h = cx.heuristic.estimate(&w.room);
            if h >= RelaxedDistance::UNREACHABLE {
                continue;
            }
        }

        // The stuck-item rule, as the serial loop applies it - marked and kept
        // beside the plain estimate, not applied: phase 2 decides (probation).
        let mut raised = h;
        if stuck && h > 0 {
            let owned;
            let verdict: &Verdict = if w.room.last_move_was_fast() {
                parent_verdict.as_deref().expect("the parent's verdict while the rule is on")
            } else {
                // The wide key only for the layout: the store's key is encoded
                // straight from the room below.
                w.room.write_state_key_for(&mut w.key, &cx.mobile);
                owned = cx.stuck.layout_verdict(&w.room, &w.key, &mut w.stuck);
                &owned
            };
            raised = cx.stuck.evaluate(verdict, &w.room, h, cx.stuck_distances);
        }

        let key = &mut keys[children * key_size..(children + 1) * key_size];
        // A fast move changes the moving fish alone, so its key is the parent's
        // with that one slot rewritten (solver/docs/046).
        let patched = w.room.last_move_was_fast()
            && cx.fish_slot[s].is_some_and(|n| {
                key.copy_from_slice(parent_key);
                cx.codec.patch_model(w.room.models(), n, key)
            });
        if !patched {
            cx.codec.encode_models(w.room.models(), key);
        }
        child_out[children] = ChildOut {
            hash: StateStore::hash(key),
            guide: raised.clamp(0, u16::MAX as i32) as u16,
            plain: h.min(u16::MAX as i32) as u16,
            symbol: move_code(s, &w.room),
            dead: raised < 0,
            finished,
        };
        children += 1;
    }

    slot_out.children = children as u32;
    slot_out.generated = generated;
}
