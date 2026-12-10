//! Port of `Solver.Parallel.cs`: parallel expansion (review P4).
//!
//! Each batch of up to 2048 live nodes popped from the same f bucket is
//! expanded in two phases:
//!
//!  1. in parallel: every worker restores its nodes into its own Room and
//!     simulates their successors, producing for each one its compact key, the
//!     key's hash, the move and the estimate - reading the state store but never
//!     writing it;
//!  2. serially, in batch order: each node's goal test, then its successors
//!     merged into the store and queue exactly as the serial loop would.
//!
//! At weight 1 this reproduces the serial search exactly (same expansions,
//! counts and answer). Workers come from a rayon pool of `threads` threads,
//! built once per thread count; each takes runs of 16 batch slots from a shared
//! counter, so a run keeps its stuck-verdict front warm.
//!
//! Phase 1 writes its per-slot results through raw pointers ([`Outputs`]): a
//! slot is claimed by exactly one worker (the counter hands each run out once),
//! which is the same disjointness the C# arrays rely on.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use ff_physics::{ModelState, Room};
use rayon::prelude::*;

use super::{SolveOptions, SolveResult, Solver, move_code, reversal_of};
use crate::exit_heuristic::ExitHeuristic;
use crate::level_reduction::LevelReduction;
use crate::relaxed_distance::RelaxedDistance;
use crate::state_key_codec::StateKeyCodec;
use crate::state_store::{OutOfMemory, StateStore};
use crate::stuck_detector::{Probe, StuckDetector, Verdict};

const BATCH_SIZE: usize = 2048;

/// Contiguous batch slots a worker takes at a time in phase 1.
const RUN_LENGTH: usize = 16;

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

/// The parallel loop's state, kept across solves (C# fields of `Solver.Parallel.cs`).
#[derive(Default)]
pub(super) struct Parallel {
    workers: Vec<Worker>,
    pool: Option<rayon::ThreadPool>,
    batch: Vec<u32>,
    slots: Vec<SlotOut>,
    children: Vec<ChildOut>,
    child_keys: Vec<u8>,
}

impl Parallel {
    pub(super) fn reset_probes(&mut self) {
        for worker in &mut self.workers {
            worker.stuck.reset();
        }
    }
}

/// What phase 1 reads, shared by every worker.
struct Context<'a> {
    codec: &'a StateKeyCodec,
    store: &'a StateStore,
    heuristic: &'a ExitHeuristic,
    reduction: &'a LevelReduction,
    stuck: &'a StuckDetector,
    symbols: &'a [char],
    mobile: &'a [usize],
    batch: &'a [u32],
    skip_reversals: bool,
    stuck_active: bool,
    stuck_distances: bool,
}

/// Raw views of the per-slot result arrays, for phase 1's workers.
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

impl Solver {
    pub(super) fn solve_parallel(
        &mut self,
        options: &SolveOptions,
        stopwatch: Instant,
    ) -> Result<SolveResult, OutOfMemory> {
        let threads = options.threads.max(1) as usize;
        self.prepare_workers(threads)?;

        let mut expanded: i64 = 0;
        let mut generated: i64 = 1;
        let mut deepest_f = 0;
        let mut next_report = options.progress_seconds;
        let key_size = self.codec.compact_size();
        let per_slot = self.symbols.len();

        while let Some((first, f)) = self.queue.try_pop() {
            // Gather a batch from this bucket only, dropping stale entries as
            // the serial loop would on popping them.
            let mut count = 0;
            let mut node = Some(first);
            while let Some(n) = node {
                let index = n as usize;
                if self.priority(self.store.cost(index) as i32, self.store.estimate(index) as i32) == f {
                    self.parallel.batch[count] = n;
                    count += 1;
                }

                node = if count < BATCH_SIZE { self.queue.try_pop_from(f) } else { None };
            }

            if count == 0 {
                continue;
            }

            if f > deepest_f {
                deepest_f = f;
                self.layers.push((f, expanded));
            }

            self.run_phase_one(threads, count);
            self.stuck.trim_if_full();

            for slot in 0..count {
                let parent = self.parallel.batch[slot] as usize;
                let g = self.store.cost(parent) as i32;

                // At weight 1 nothing in this batch can have been improved by an
                // earlier node's children; above it, one can.
                if self.priority(g, self.store.estimate(parent) as i32) != f {
                    continue;
                }

                let out = self.parallel.slots[slot];
                if out.solved {
                    return Ok(SolveResult::new(
                        Some(self.reconstruct(parent)),
                        options.weight <= 1.0,
                        "solved",
                        expanded,
                        generated,
                        self.store.count(),
                        self.proven_bound(f),
                        stopwatch.elapsed(),
                    ));
                }

                expanded += 1;
                generated += out.generated as i64;

                if g + 1 > u16::MAX as i32 {
                    panic!("path longer than 65,535 moves - the state store keeps costs in 16 bits");
                }

                let base = slot * per_slot;
                let parent_estimate = self.store.estimate(parent) as i32;

                for c in 0..out.children as usize {
                    let o = base + c;
                    let child = self.parallel.children[o];

                    // Phase 1 computed the estimate with and without the
                    // stuck-item rule; the choice is made here, in serial order,
                    // so a probation ending mid-batch takes effect exactly where
                    // the serial loop's would.
                    let mut h = child.plain as i32;
                    if !child.finished {
                        if self.stuck_active {
                            if child.dead {
                                self.count_stuck_prune(expanded);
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

                    let key = &self.parallel.child_keys[o * key_size..(o + 1) * key_size];
                    let (index, added) = self.store.find_or_add_hashed(key, child.hash)?;
                    if !added && g + 1 >= self.store.cost(index) as i32 {
                        continue;
                    }

                    self.store.set_parent(index, parent as i32);
                    self.store.set_cost(index, (g + 1) as u16);
                    self.store.set_estimate(index, guide);
                    self.store.set_move_code(index, child.symbol);
                    let priority = self.priority(g + 1, guide as i32);
                    self.queue.push(index as u32, priority);
                }

                self.report_progress(options, stopwatch, expanded, f, &mut next_report);
                self.end_stuck_probation(expanded);

                if expanded >= options.max_nodes {
                    return Ok(self.abandoned("node limit reached", expanded, generated, deepest_f, stopwatch));
                }

                if (expanded & 0xFFF) == 0
                    && let Some(status) = self.memory_stop(expanded, generated, deepest_f)
                {
                    return Ok(self.abandoned(&status, expanded, generated, deepest_f, stopwatch));
                }
            }

            if let Some(limit) = options.time_limit
                && stopwatch.elapsed() > limit
            {
                return Ok(self.abandoned("time limit reached", expanded, generated, deepest_f, stopwatch));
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

    fn prepare_workers(&mut self, threads: usize) -> Result<(), OutOfMemory> {
        if self.parallel.workers.len() != threads || self.parallel.pool.is_none() {
            let mut workers = Vec::with_capacity(threads);
            for _ in 0..threads {
                workers.push(Worker {
                    // The level already built a room once (Solver::new), so this cannot fail.
                    room: Room::new(std::sync::Arc::clone(self.room.level_arc())).expect("a room for a worker"),
                    key: vec![0; self.key.len()],
                    wide: vec![0; self.wide.len()],
                    undo: vec![ModelState::default(); self.mobile.len()],
                    stuck: self.stuck.new_probe(),
                });
            }

            self.parallel.workers = workers;
            self.parallel.pool = Some(
                rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .thread_name(|i| format!("ffsolve-worker-{i}"))
                    .build()
                    .expect("a thread pool for parallel expansion"),
            );
        }

        if self.parallel.batch.len() < BATCH_SIZE {
            let children = BATCH_SIZE * self.symbols.len();
            self.parallel.batch = vec![0; BATCH_SIZE];
            self.parallel.slots = vec![SlotOut::default(); BATCH_SIZE];
            self.parallel.children = vec![ChildOut::default(); children];
            let mut keys = Vec::new();
            keys.try_reserve_exact(children * self.codec.compact_size())?;
            keys.resize(children * self.codec.compact_size(), 0);
            self.parallel.child_keys = keys;
        }

        Ok(())
    }

    fn run_phase_one(&mut self, threads: usize, count: usize) {
        let Solver {
            parallel,
            codec,
            store,
            heuristic,
            reduction,
            stuck,
            symbols,
            mobile,
            skip_reversals,
            stuck_active,
            stuck_distances,
            ..
        } = self;
        let Parallel { workers, pool, batch, slots, children, child_keys } = parallel;

        let context = Context {
            codec,
            store,
            heuristic,
            reduction,
            stuck,
            symbols,
            mobile,
            batch: &batch[..count],
            skip_reversals: *skip_reversals,
            // Read once per batch: the rule only switches off in phase 2.
            stuck_active: *stuck_active,
            stuck_distances: *stuck_distances,
        };
        let outputs = Outputs {
            slots: slots.as_mut_ptr(),
            children: children.as_mut_ptr(),
            keys: child_keys.as_mut_ptr(),
            per_slot: symbols.len(),
            key_size: codec.compact_size(),
            len: count.min(slots.len()),
        };

        // Small batches (the first few f layers) are not worth waking threads for.
        let active = threads.min((count / 16).max(1));
        if active == 1 {
            let worker = &mut workers[0];
            for slot in 0..count {
                // SAFETY: a single thread, each slot once.
                let (slot_out, child_out, keys) = unsafe { outputs.slot(slot) };
                expand_into_batch(&context, worker, slot, slot_out, child_out, keys);
            }

            return;
        }

        // Slots are handed out in small contiguous runs: neighbouring slots are
        // mostly siblings sharing an item layout, so a run keeps a worker's
        // stuck-verdict front warm, while a shared counter balances the load.
        let next = AtomicUsize::new(0);
        let pool = pool.as_ref().expect("prepare_workers built the pool");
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
                        expand_into_batch(&context, worker, slot, slot_out, child_out, keys);
                    }
                }
            });
        });
    }
}

/// Phase 1 for one batch slot: the serial loop's per-node work, minus every
/// write to shared state.
fn expand_into_batch(
    cx: &Context<'_>,
    w: &mut Worker,
    slot: usize,
    slot_out: &mut SlotOut,
    child_out: &mut [ChildOut],
    keys: &mut [u8],
) {
    let node = cx.batch[slot] as usize;
    cx.codec.decode(cx.store.key(node), &mut w.wide);
    w.room.restore_mobile(&w.wide, cx.mobile);

    slot_out.children = 0;
    slot_out.generated = 0;
    slot_out.solved = w.room.is_solved();
    if slot_out.solved {
        return;
    }

    let key_size = cx.codec.compact_size();
    let mut children = 0usize;
    let mut generated = 0u32;
    let mut restore_needed = false;
    w.room.save_mobile(&mut w.undo, cx.mobile);
    let stuck = cx.stuck_active;
    let parent_verdict = if stuck { Some(cx.stuck.layout_verdict(&w.room, &w.wide, &mut w.stuck)) } else { None };

    // Phase 1 only reads the store; phase 2 writes it between batches.
    let reversal = if cx.skip_reversals { reversal_of(cx.store.move_code(node)) } else { -1 };
    for s in 0..cx.symbols.len() {
        if s as i32 == reversal {
            continue;
        }

        if restore_needed {
            w.room.restore_mobile_from(&w.undo, cx.mobile);
        }

        restore_needed = true;
        if !w.room.apply_move(cx.symbols[s]) {
            continue;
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

        w.room.write_state_key_for(&mut w.key, cx.mobile);

        // The stuck-item rule, as the serial loop applies it - marked and kept
        // beside the plain estimate, not applied: phase 2 decides (probation).
        let mut raised = h;
        if stuck && h > 0 {
            let owned;
            let verdict: &Verdict = if w.room.last_move_was_fast() {
                parent_verdict.as_deref().expect("the parent's verdict while the rule is on")
            } else {
                owned = cx.stuck.layout_verdict(&w.room, &w.key, &mut w.stuck);
                &owned
            };
            raised = cx.stuck.evaluate(verdict, &w.room, h, cx.stuck_distances);
        }

        let key = &mut keys[children * key_size..(children + 1) * key_size];
        cx.codec.encode(&w.key, key);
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
