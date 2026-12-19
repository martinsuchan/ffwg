//! Port of `Solver.cs` (+ `Solver.Parallel.cs` in [`parallel`]): A* over
//! settled states, one move symbol per edge.
//!
//! What makes it tractable, in order of how much it matters (solver/docs/011):
//! the level reduction ([`LevelReduction`]), duplicate detection (the
//! [`StateStore`]), an admissible walls-only heuristic ([`ExitHeuristic`]) and,
//! a distant last, the dead-end rules (`is_dead_end`). The stuck-item rule
//! ([`StuckDetector`], docs/020-021) prunes and raises estimates on top.
//!
//! **Expansion order is the C# one exactly**, so expanded / generated / stored
//! counts and the answer are identical to C#: a FIFO bucket queue, successors
//! in unit order (u/d/l/r per fish), the reversal skip after a fast move
//! (docs/028), stale entries skipped on pop, the goal tested at pop, the
//! dead-end checks in the same order, pathmax, the parent's stuck verdict for
//! fast-move children, the stuck probation ending at exactly the same
//! expansion, the memory check every 4096 expansions and the time check after
//! each expansion.
//!
//! # Deviations from C#
//!
//! - No `Observer` (the live view, `ffsolve solve --view`): out of scope.
//! - C# catches `OutOfMemoryException` anywhere in the search; here the
//!   store's fallible allocations ([`OutOfMemory`]) end the search with the same
//!   `out of memory` result. Other allocations abort as usual in Rust.
//! - Where C# throws `InvalidOperationException` mid-search (a frozen model
//!   moved, a path over 65,535 moves) this panics with the same message.
//! - The per-layout `WorkHeuristic` cache (`--work`) holds `Arc<WorkHeuristic>`
//!   built on the first lookup of a layout, which is when C# builds it too.
//! - Progress lines report [`Solver::memory_bytes`] where C# reports
//!   `GC.GetTotalMemory`.

mod parallel;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ff_physics::{Level, ModelState, Room};

use crate::bucket_queue::BucketQueue;
use crate::exit_heuristic::ExitHeuristic;
use crate::growth_estimate::GrowthEstimate;
use crate::level_reduction::LevelReduction;
use crate::memory_guard::{Lease, MemoryGuard};
use crate::relaxed_distance::RelaxedDistance;
use crate::solver_key::SolverKey;
use crate::state_store::{OutOfMemory, StateStore};
use crate::stuck_detector::{Probe, StuckDetector, Verdict, VerdictHandle};
use crate::work_heuristic::WorkHeuristic;

/// Which redundant-ordering reduction to apply, if any (solver/docs/011).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PartialOrderMode {
    /// No reduction.
    #[default]
    Off,
    /// Compare each successor against the move that produced its parent.
    Pairwise,
    /// Carry a set of forbidden moves, skipped before the physics runs.
    SleepSets,
}

/// A progress line sink (C# `Action<string>`).
pub type ProgressFn = Arc<dyn Fn(&str) + Send + Sync>;

/// C# `SolveOptions` (a record: clone and change fields for `with`).
#[derive(Clone)]
pub struct SolveOptions {
    /// Heuristic weight. 1.0 is plain A* and returns a provably shortest
    /// solution; above 1.0 trades that guarantee for reach.
    pub weight: f64,
    pub max_nodes: i64,
    /// Stops the search when the machine runs out of memory (solver/docs/041),
    /// checked every 4096 expansions; also vetoes doublings of the store's buckets.
    pub memory: Option<Arc<MemoryGuard>>,
    pub time_limit: Option<Duration>,
    pub progress: Option<ProgressFn>,
    /// How often to call `progress`, in seconds.
    pub progress_seconds: f64,
    /// Off by default: both were measured and neither pays (solver/docs/011).
    pub partial_order: PartialOrderMode,
    /// Toll for routing a fish through movable items (`WorkHeuristic`); above
    /// zero gives up the shortest-solution guarantee.
    pub work_penalty: i32,
    /// The stuck-item rule (docs/020), on by default.
    pub detect_stuck: bool,
    /// Expansions the stuck-item rule gets to prove itself; 0 keeps it on throughout.
    pub stuck_probation: i64,
    /// Whether the stuck-item rule also raises estimates (docs/021).
    pub stuck_distances: bool,
    /// Store states differing only in which identical item stands where as one (docs/022).
    pub merge_identical_items: bool,
    /// Skip the symbol that undoes the last fast move (docs/028); plain A* only.
    pub skip_reversals: bool,
    /// Worker threads for expanding nodes (review P4); same counts as 1 at weight 1.
    pub threads: i32,
}

impl Default for SolveOptions {
    fn default() -> SolveOptions {
        SolveOptions {
            weight: 1.0,
            max_nodes: 20_000_000,
            memory: None,
            time_limit: None,
            progress: None,
            progress_seconds: 1.0,
            partial_order: PartialOrderMode::Off,
            work_penalty: 0,
            detect_stuck: true,
            stuck_probation: 1 << 20,
            stuck_distances: true,
            merge_identical_items: true,
            skip_reversals: true,
            threads: 1,
        }
    }
}

/// C# `SolveResult`.
#[derive(Clone, Debug, PartialEq)]
pub struct SolveResult {
    pub moves: Option<String>,
    pub optimal: bool,
    pub status: String,
    pub expanded: i64,
    pub generated: i64,
    pub states_stored: i32,
    pub deepest_f: i32,
    pub elapsed: Duration,
}

impl SolveResult {
    pub fn solved(&self) -> bool {
        self.moves.is_some()
    }

    fn new(
        moves: Option<String>,
        optimal: bool,
        status: &str,
        expanded: i64,
        generated: i64,
        stored: usize,
        deepest_f: i32,
        elapsed: Duration,
    ) -> SolveResult {
        SolveResult {
            moves,
            optimal,
            status: status.to_string(),
            expanded,
            generated,
            states_stored: stored as i32,
            deepest_f,
            elapsed,
        }
    }
}

/// The partial-order reduction's view of a state (C# `Node`, 8 bytes).
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
struct Node {
    mv: u16,
    mover: u8,
    x0: u8,
    y0: u8,
    x1: u8,
    y1: u8,
    /// Moves that must not be tried from this state, one bit per symbol.
    sleep: u8,
}

const NO_MOVER: u8 = 0xFF;

const LAYOUT_CACHE_LIMIT: usize = 262_144;

// The store's move byte: the symbol index in the low six bits, and above it
// how that move changed the room (SolveOptions::skip_reversals).
const MOVE_SYMBOL: u8 = 0x3F;
const MADE_BY_TURN: u8 = 0x40; // a fast turn on the spot
const MADE_BY_FISH_STEP: u8 = 0x80; // a fast step: only the fish moved

/// An open-list entry: the state, and the estimate and move code it was queued
/// with. The store keeps neither (solver/docs/047); a state updated after its
/// first push has its latest pair in [`Latest`], which every check reads, so
/// the stale test, pathmax and the reversal see exactly what a store column
/// would hold. 7 bytes.
#[derive(Clone, Copy, Default)]
#[repr(C, packed)]
struct Open {
    index: u32,
    h: u16,
    mv: u8,
}

impl Open {
    #[inline]
    fn index(self) -> usize {
        self.index as usize
    }
}

/// The latest estimate and move code of every state updated after it was
/// first queued (a cheaper path found), flagged in a bitset so the common
/// case - one push per state - never hashes.
#[derive(Default)]
struct Latest {
    flags: Vec<u64>,
    map: HashMap<u32, (u16, u8)>,
}

impl Latest {
    fn clear(&mut self) {
        self.flags.fill(0);
        self.map.clear();
    }

    /// The entry's estimate and move code as they stand now.
    #[inline]
    fn of(&self, open: Open) -> (u16, u8) {
        let i = open.index();
        if self.flags.get(i >> 6).is_some_and(|w| w & (1 << (i & 63)) != 0) {
            self.map[&(i as u32)]
        } else {
            (open.h, open.mv)
        }
    }

    /// Records the values a state already in the store was queued again with.
    fn update(&mut self, index: usize, h: u16, mv: u8) {
        let w = index >> 6;
        if w >= self.flags.len() {
            self.flags.resize((w + 1).max(self.flags.len() * 2), 0);
        }

        self.flags[w] |= 1 << (index & 63);
        self.map.insert(index as u32, (h, mv));
    }

    fn memory_bytes(&self) -> i64 {
        (self.flags.capacity() * 8 + self.map.capacity() * (size_of::<(u32, (u16, u8))>() + 1)) as i64
    }
}

/// C# `1 << s` on an `int` (the shift count is taken mod 32).
#[inline]
fn bit(s: usize) -> u32 {
    1u32 << (s & 31)
}

/// The A* solver. One per level; reusable across [`solve`](Self::solve) calls.
pub struct Solver {
    reduction: LevelReduction,
    room: Room,
    mobile: Vec<usize>,
    symbols: Vec<char>,
    key: Vec<u8>,

    store: StateStore,
    codec: SolverKey,
    compact: Vec<u8>,
    wide: Vec<u8>,

    heuristic: ExitHeuristic,

    // Per item layout (only with a toll): the guiding estimate.
    layouts: HashMap<Box<[u8]>, Arc<WorkHeuristic>>,
    item_slots: Vec<usize>,
    unit_slots: Vec<usize>,
    last_layout_bytes: Vec<u8>,
    layout_scratch: Vec<u8>,
    last_layout: Option<Arc<WorkHeuristic>>,

    /// Shared with the parallel loop's phase-1 job (solver/docs/045).
    stuck: Arc<StuckDetector>,
    stuck_probe: Probe,

    work_penalty: i32,
    stuck_active: bool,
    stuck_distances: bool,
    stuck_pruned: i64,
    stuck_raised: i64,
    stuck_probation: i64,
    stuck_first_prune: i64,

    symbol_unit: [u8; 128],
    symbol_rank: [u8; 128],
    unit_model: Vec<usize>,
    unit_bounds: Vec<(i32, i32, i32, i32)>,
    slot_of_model: Vec<u8>,
    mode: PartialOrderMode,
    tried: [Node; 16],

    undo: Vec<ModelState>,
    po: Vec<Node>,
    queue: BucketQueue<Open>,
    latest: Latest,

    weight: f64,
    skip_reversals: bool,

    layers: Vec<(i32, i64)>,
    lease: Option<Lease>,
    memory_expanded: i64,
    memory_generated: i64,
    memory_deepest_f: i32,

    parallel: parallel::Parallel,
}

impl Solver {
    /// C# `new Solver(level, reduction)`; `None` computes the reduction
    /// (`LevelReduction::compute`). Errors: a room that cannot be built, or a
    /// level whose move symbols are not four per fish in u/d/l/r order.
    pub fn new(level: &Arc<Level>, reduction: Option<LevelReduction>) -> ff_physics::Result<Solver> {
        let reduction = match reduction {
            Some(r) => r,
            None => LevelReduction::compute(level)?,
        };

        let mut room = Room::new(Arc::clone(level))?;
        room.set_record_touches(false); // nothing in A* reads TouchDir
        let mobile = reduction.mobile_models.clone();
        let key = vec![0u8; reduction.state_key_size()];
        // The layout table (solver/docs/047); FFSOLVE_PLAIN_KEY=1 keeps the
        // whole compact key per state, for comparisons.
        let split = std::env::var_os("FFSOLVE_PLAIN_KEY").is_none();
        let codec = SolverKey::new(level, &mobile, split);
        let store = StateStore::lean(codec.compact_size());
        let compact = vec![0u8; codec.compact_size()];
        let wide = vec![0u8; reduction.state_key_size()];

        let symbols = move_symbols(level, &room)?;

        let heuristic = ExitHeuristic::new(level, &reduction);

        let mut symbol_unit = [NO_MOVER; 128];
        for (u, unit) in level.units.iter().enumerate() {
            for c in unit.symbols() {
                if (c as u32) < 128 {
                    symbol_unit[c as usize] = u as u8;
                }
            }
        }

        let mut symbol_rank = [0u8; 128];
        for (s, &c) in symbols.iter().enumerate() {
            symbol_rank[c as usize & 127] = s as u8;
        }

        let unit_model: Vec<usize> = level.units.iter().map(|u| u.model).collect();
        let item_slots: Vec<usize> = (0..mobile.len()).filter(|&i| !unit_model.contains(&mobile[i])).collect();
        let unit_slots: Vec<usize> =
            unit_model.iter().map(|&m| mobile.iter().position(|&x| x == m).unwrap_or(usize::MAX)).collect();
        let stuck = Arc::new(StuckDetector::new(level, &reduction, &mobile)?);
        let stuck_probe = stuck.new_probe();
        let layout_len = item_slots.len() * 5 + unit_slots.len();

        let unit_bounds = level
            .units
            .iter()
            .map(|unit| {
                let shape = &level.models[unit.model].shape;
                let (mut min_x, mut min_y, mut max_x, mut max_y) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                for m in 0..shape.mark_x.len() {
                    min_x = min_x.min(shape.mark_x[m] as i32);
                    max_x = max_x.max(shape.mark_x[m] as i32);
                    min_y = min_y.min(shape.mark_y[m] as i32);
                    max_y = max_y.max(shape.mark_y[m] as i32);
                }

                (min_x, min_y, max_x, max_y)
            })
            .collect();

        let mut slot_of_model = vec![NO_MOVER; level.models.len()];
        for (i, &m) in mobile.iter().enumerate() {
            slot_of_model[m] = i as u8;
        }

        Ok(Solver {
            undo: vec![ModelState::default(); mobile.len()],
            reduction,
            room,
            mobile,
            symbols,
            key,
            store,
            codec,
            compact,
            wide,
            heuristic,
            layouts: HashMap::new(),
            item_slots,
            unit_slots,
            last_layout_bytes: vec![0; layout_len],
            layout_scratch: vec![0; layout_len],
            last_layout: None,
            stuck,
            stuck_probe,
            work_penalty: 0,
            stuck_active: false,
            stuck_distances: false,
            stuck_pruned: 0,
            stuck_raised: 0,
            stuck_probation: 0,
            stuck_first_prune: 0,
            symbol_unit,
            symbol_rank,
            unit_model,
            unit_bounds,
            slot_of_model,
            mode: PartialOrderMode::Off,
            tried: [Node::default(); 16],
            po: Vec::new(),
            queue: BucketQueue::of(),
            latest: Latest::default(),
            weight: 1.0,
            skip_reversals: false,
            layers: Vec::new(),
            lease: None,
            memory_expanded: 0,
            memory_generated: 0,
            memory_deepest_f: 0,
            parallel: parallel::Parallel::default(),
        })
    }

    pub fn reduction(&self) -> &LevelReduction {
        &self.reduction
    }

    /// Bytes held by the search's own structures - store, partial-order nodes
    /// and open list - at their current capacity (C# `MemoryBytes`).
    pub fn memory_bytes(&self) -> i64 {
        self.store.memory_bytes()
            + (self.po.len() as i64 * size_of::<Node>() as i64)
            + self.queue.memory_bytes()
            + self.latest.memory_bytes()
            + self.codec.memory_bytes()
    }

    /// The last solve's growth per +1 of f (solver/docs/042), or 0 when f is no
    /// lower bound (weight above 1, a toll) or the run was too short to tell.
    pub fn growth(&self) -> f64 {
        if self.weight <= 1.0 && self.work_penalty <= 0 { GrowthEstimate::from_marks(&self.layers) } else { 0.0 }
    }

    /// The last solve's marks: each new f, with the expansions done when it was first reached.
    pub fn layers(&self) -> &[(i32, i64)] {
        &self.layers
    }

    /// States the stuck-item rule discarded in the last solve.
    pub fn stuck_pruned(&self) -> i64 {
        self.stuck_pruned
    }

    /// States whose estimate the stuck-wall distances raised in the last solve.
    pub fn stuck_raised(&self) -> i64 {
        self.stuck_raised
    }

    /// Whether the stuck-item rule was still on when the last solve ended.
    pub fn stuck_active(&self) -> bool {
        self.stuck_active
    }

    /// The expansion during which the stuck-item rule first discarded a state, or 0.
    pub fn stuck_first_prune_at(&self) -> i64 {
        self.stuck_first_prune
    }

    /// The shared stuck detector (diagnostics: analyses, analysis time).
    pub fn stuck_detector(&self) -> &StuckDetector {
        &self.stuck
    }

    // --- white-box hooks (C# tests reach these by reflection) -------------

    /// The search's own room (C# private `_room`).
    #[doc(hidden)]
    pub fn room_mut(&mut self) -> &mut Room {
        &mut self.room
    }

    #[doc(hidden)]
    pub fn room(&self) -> &Room {
        &self.room
    }

    /// The state key's model set (C# private `_mobile`).
    #[doc(hidden)]
    pub fn mobile(&self) -> &[usize] {
        &self.mobile
    }

    /// The current state key (C# private `_key`).
    #[doc(hidden)]
    pub fn key(&self) -> &[u8] {
        &self.key
    }

    /// `room.WriteStateKey(_key, _mobile)`, as the C# tests do before asking
    /// [`no_way_out`](Self::no_way_out) or [`stuck_estimate`](Self::stuck_estimate).
    #[doc(hidden)]
    pub fn write_key(&mut self) {
        self.room.write_state_key_for(&mut self.key, &self.mobile);
    }

    /// C# private `NoWayOut()`: whether the current state has no solution
    /// because something that has to leave never can. `key` must hold the
    /// current state ([`write_key`](Self::write_key)).
    #[doc(hidden)]
    pub fn no_way_out(&mut self) -> bool {
        self.stuck.no_way_out(&self.room, &self.key, &mut self.stuck_probe)
    }

    /// C# private `StuckEstimate()`: the estimate with the stuck-item rule on,
    /// before pathmax; `RelaxedDistance::UNREACHABLE` for a condemned state.
    #[doc(hidden)]
    pub fn stuck_estimate(&mut self) -> i32 {
        let h = self.heuristic.estimate(&self.room);
        if h <= 0 || h >= RelaxedDistance::UNREACHABLE {
            return h;
        }

        let verdict = self.stuck.layout_verdict(&self.room, &self.key, &mut self.stuck_probe);
        let raised = self.stuck.evaluate(&verdict, &self.room, h, true);
        if raised < 0 { RelaxedDistance::UNREACHABLE } else { raised }
    }

    // --- the search --------------------------------------------------------

    pub fn solve(&mut self, options: &SolveOptions) -> SolveResult {
        let started = Instant::now();
        self.lease = options.memory.as_ref().map(|guard| guard.register());
        self.store.set_growth_gate(self.lease.as_ref().map(|lease| lease.growth_gate()));
        self.memory_expanded = 0;
        self.memory_generated = 0;
        self.memory_deepest_f = 0;
        self.layers.clear();

        let result = self.solve_core(options);

        self.store.set_growth_gate(None);
        self.lease = None;
        match result {
            Ok(result) => result,
            // The guard should stop the search well before this; if an
            // allocation fails anyway, report how far it got rather than crash.
            Err(OutOfMemory) => SolveResult::new(
                None,
                false,
                "out of memory",
                self.memory_expanded,
                self.memory_generated,
                self.store.count(),
                self.proven_bound(self.memory_deepest_f),
                started.elapsed(),
            ),
        }
    }

    /// The memory check, every 4096 expansions: a status to abandon with, or
    /// `None` to go on. Also records the counts for an out-of-memory result.
    fn memory_stop(&mut self, expanded: i64, generated: i64, deepest_f: i32) -> Option<String> {
        self.memory_expanded = expanded;
        self.memory_generated = generated;
        self.memory_deepest_f = deepest_f;
        let lease = self.lease.as_ref()?;

        // Indices are ints; well before they run out is as far as the store goes.
        if self.store.count() >= (i32::MAX - (1 << 20)) as usize {
            return Some("memory limit reached (state index full)".to_string());
        }

        lease.should_stop(self.memory_bytes()).map(|why| format!("memory limit reached ({why})"))
    }

    fn solve_core(&mut self, options: &SolveOptions) -> Result<SolveResult, OutOfMemory> {
        let stopwatch = Instant::now();
        self.weight = options.weight;
        self.mode = options.partial_order;
        self.work_penalty = options.work_penalty;
        self.stuck_active = options.detect_stuck;
        self.stuck_distances = options.stuck_distances;
        self.stuck_pruned = 0;
        self.stuck_raised = 0;
        self.stuck_first_prune = 0;
        self.stuck_probation = options.stuck_probation;
        self.layouts.clear();
        self.last_layout = None;
        self.stuck.clear();
        self.stuck_probe.reset();
        self.codec.set_canonical(options.merge_identical_items);
        self.codec.clear();
        self.skip_reversals = options.skip_reversals && options.partial_order == PartialOrderMode::Off;
        Arc::get_mut(&mut self.stuck)
            .expect("no phase-1 job outlives a solve")
            .set_canonical(options.merge_identical_items);
        self.parallel.reset_probes();
        self.store.clear();
        self.queue.clear();
        self.latest.clear();
        self.room.reset();

        if self.room.is_solved() {
            return Ok(SolveResult::new(Some(String::new()), true, "already solved", 0, 0, 0, 0, stopwatch.elapsed()));
        }

        self.room.write_state_key_for(&mut self.key, &self.mobile);
        let start_h = self.heuristic.estimate(&self.room);
        if start_h >= RelaxedDistance::UNREACHABLE {
            return Ok(SolveResult::new(
                None,
                false,
                "unsolvable: a goal is unreachable from the start",
                0,
                0,
                0,
                0,
                stopwatch.elapsed(),
            ));
        }

        if self.stuck_active && self.no_way_out() {
            return Ok(SolveResult::new(
                None,
                false,
                "unsolvable: a fish is already walled in",
                0,
                0,
                0,
                0,
                stopwatch.elapsed(),
            ));
        }

        let start_guide = self.guide(start_h);
        if start_guide >= WorkHeuristic::UNREACHABLE {
            return Ok(SolveResult::new(
                None,
                false,
                "unsolvable: the guiding estimate finds no way out",
                0,
                0,
                0,
                0,
                stopwatch.elapsed(),
            ));
        }

        self.codec.encode(&self.key, &mut self.compact);
        let (start_index, _) = self.store.find_or_add(&self.compact)?;
        self.store.set_parent(start_index, -1);
        self.store.set_cost(start_index, 0);
        let start_guide = start_guide.min(u16::MAX as i32) as u16;
        if self.mode != PartialOrderMode::Off {
            self.ensure_po(start_index);
            self.po[start_index] = Node { mover: NO_MOVER, mv: 0, ..Node::default() };
        }

        let start_priority = self.priority(0, start_guide as i32);
        self.queue.push(Open { index: start_index as u32, h: start_guide, mv: 0 }, start_priority);

        // Plain A* at weight 1 takes the batched loop on one thread too: simulating
        // a batch first and merging it afterwards lets the merge prefetch the store
        // ahead (solver/docs/045), about 1.15x serially, with the same counts as
        // the loop below. Above weight 1 the batches change the order (a child can
        // land below the current bucket), so one thread keeps the loop below, which
        // also serves the partial-order reductions and the toll.
        // Deviation from C#: the time limit is checked per batch, not per expansion.
        if (options.threads > 1 || options.weight <= 1.0)
            && self.mode == PartialOrderMode::Off
            && self.work_penalty <= 0
        {
            return self.solve_parallel(options, stopwatch);
        }

        let mut expanded: i64 = 0;
        let mut generated: i64 = 1;
        let mut deepest_f = 0;
        let mut next_report = options.progress_seconds;

        // Lowest f first. A push below the current bucket - possible above
        // weight 1, or with the toll - pulls the cursor back (BucketQueue).
        while let Some((node, f)) = self.queue.try_pop() {
            let node_index = node.index();
            let g = self.store.cost(node_index) as i32;
            let (node_h, node_mv) = self.latest.of(node);

            // A state reached again more cheaply is updated in place and queued
            // again; the older, dearer queue entry is now stale.
            if self.priority(g, node_h as i32) != f {
                continue;
            }

            // Every state with a smaller f has been expanded, so this is a
            // proven lower bound on the answer (only at weight 1; see proven_bound).
            if f > deepest_f {
                deepest_f = f;
                self.layers.push((f, expanded));
            }

            self.codec.decode(self.store.key(node_index), &mut self.wide);
            self.room.restore_mobile(&self.wide, &self.mobile);

            // The goal is tested when a state is POPPED, not when it is
            // generated, and that is what makes "shortest" true.
            if self.room.is_solved() {
                return Ok(SolveResult::new(
                    Some(self.reconstruct(node_index)),
                    options.weight <= 1.0 && options.work_penalty <= 0,
                    "solved",
                    expanded,
                    generated,
                    self.store.count(),
                    self.proven_bound(f),
                    stopwatch.elapsed(),
                ));
            }

            expanded += 1;

            let sleep: u8 = if self.mode == PartialOrderMode::SleepSets { self.po[node_index].sleep } else { 0 };
            let reversal: i32 = if self.skip_reversals { reversal_of(node_mv) } else { -1 };
            let mut done: u8 = 0;
            let mut restore_needed = false;
            self.room.save_mobile(&mut self.undo, &self.mobile);

            // The parent's stuck verdict, for every child that only moved a
            // fish: same items, same layout, same verdict.
            let parent_verdict: Option<VerdictHandle> = if self.stuck_active {
                Some(self.stuck.layout_verdict(&self.room, &self.wide, &mut self.stuck_probe))
            } else {
                None
            };
            let parent_estimate = node_h as i32;

            for s in 0..self.symbols.len() {
                // A sleeping move is skipped here, before the physics runs.
                if (sleep as u32 & bit(s)) != 0 || s as i32 == reversal {
                    continue;
                }

                let symbol = self.symbols[s];
                if restore_needed {
                    // Undo the previous move rather than rebuilding this state
                    // from its key (docs/011).
                    self.room.restore_mobile_from(&self.undo, &self.mobile);
                }

                restore_needed = true;

                if !self.room.apply_move(symbol) {
                    continue;
                }

                if let Err(message) = self.reduction.throw_if_frozen_moved(&self.room) {
                    panic!("{message}");
                }

                generated += 1;

                let mut h;
                let finished = self.room.is_solved();
                if finished {
                    // Queued like any other state, recognised when popped; it
                    // bypasses is_dead_end (a finished room cannot move).
                    h = 0;
                } else {
                    match self.is_dead_end() {
                        Some(estimate) => h = estimate,
                        None => continue,
                    }
                }

                self.room.write_state_key_for(&mut self.key, &self.mobile);

                // After the key is written, and after is_dead_end: a dead state is
                // dropped; a live one gets its estimate raised (docs/021).
                if self.stuck_active && h > 0 {
                    let owned;
                    let verdict: &Verdict = if self.room.last_move_was_fast() {
                        parent_verdict.as_deref().expect("the parent's verdict while the rule is on")
                    } else {
                        owned = self.stuck.layout_verdict(&self.room, &self.key, &mut self.stuck_probe);
                        &owned
                    };
                    let raised = self.stuck.evaluate(verdict, &self.room, h, self.stuck_distances);
                    if raised < 0 {
                        self.count_stuck_prune(expanded);
                        continue;
                    }

                    if raised > h {
                        self.stuck_raised += 1;
                        h = raised;
                    }
                }

                // Pathmax: never more than one below the parent's estimate. A
                // finished room keeps 0; with the toll the estimate is left alone.
                if !finished && self.work_penalty <= 0 {
                    h = h.max(parent_estimate - 1);
                }

                let mut guide = self.guide(h);
                if guide >= WorkHeuristic::UNREACHABLE {
                    continue;
                }

                guide = guide.min(u16::MAX as i32);
                let child_f = self.priority(g + 1, guide);

                let mut child = Node { mover: NO_MOVER, mv: symbol as u16, ..Node::default() };
                if self.mode != PartialOrderMode::Off {
                    self.classify_simple_move(symbol, &mut child);

                    if self.mode == PartialOrderMode::Pairwise {
                        if self.is_redundant_ordering(&self.po[node_index], &child, symbol) {
                            continue;
                        }
                    } else {
                        child.sleep = self.sleep_set_for(&child, done);
                        self.tried[s] = child;
                        done |= bit(s) as u8;
                    }
                }

                if g + 1 > u16::MAX as i32 {
                    panic!("path longer than 65,535 moves - the state store keeps costs in 16 bits");
                }

                self.codec.encode(&self.key, &mut self.compact);
                let (child_index, added) = self.store.find_or_add(&self.compact)?;
                if !added {
                    let known = self.store.cost(child_index) as i32;
                    if g + 1 > known {
                        continue;
                    }

                    if g + 1 == known {
                        // Same cost: only worth expanding again if this path
                        // forbids less than the stored expansion did.
                        if self.mode != PartialOrderMode::SleepSets {
                            continue;
                        }

                        let merged = self.po[child_index].sleep & child.sleep;
                        if merged == self.po[child_index].sleep {
                            continue;
                        }

                        child.sleep = merged;
                    } else if self.mode == PartialOrderMode::SleepSets {
                        child.sleep &= self.po[child_index].sleep;
                    }
                }

                self.store.set_parent(child_index, node_index as i32);
                self.store.set_cost(child_index, (g + 1) as u16);
                let mv = move_code(s, &self.room);
                if !added {
                    self.latest.update(child_index, guide as u16, mv);
                }

                if self.mode != PartialOrderMode::Off {
                    self.ensure_po(child_index);
                    self.po[child_index] = child;
                }

                self.queue.push(Open { index: child_index as u32, h: guide as u16, mv }, child_f);
            }

            self.report_progress(options, stopwatch, expanded, f, &mut next_report);
            self.stuck.trim_if_full();
            self.end_stuck_probation(expanded);

            if expanded >= options.max_nodes {
                return Ok(self.abandoned("node limit reached", expanded, generated, deepest_f, stopwatch));
            }

            if (expanded & 0xFFF) == 0
                && let Some(status) = self.memory_stop(expanded, generated, deepest_f)
            {
                return Ok(self.abandoned(&status, expanded, generated, deepest_f, stopwatch));
            }

            if let Some(limit) = options.time_limit
                && stopwatch.elapsed() > limit
            {
                return Ok(self.abandoned("time limit reached", expanded, generated, deepest_f, stopwatch));
            }
        }

        Ok(SolveResult::new(
            None,
            options.weight <= 1.0 && options.work_penalty <= 0,
            "exhausted: no solution exists",
            expanded,
            generated,
            self.store.count(),
            self.proven_bound(deepest_f),
            stopwatch.elapsed(),
        ))
    }

    /// The estimate the open list is ordered by: the admissible one, unless a
    /// toll is in use. `key` must already hold the current state.
    fn guide(&mut self, admissible: i32) -> i32 {
        if self.work_penalty <= 0 || admissible <= 0 {
            return admissible;
        }

        let work = self.layout_for();

        // Never below the admissible bound: on a goal_out level the toll is
        // zero and would otherwise blind the search (review C4).
        admissible.max(work.estimate(&self.room))
    }

    fn count_stuck_prune(&mut self, expanded: i64) {
        if self.stuck_pruned == 0 {
            self.stuck_first_prune = expanded;
        }

        self.stuck_pruned += 1;
    }

    /// Switches the stuck-item rule off once its probation ends with nothing
    /// discarded or raised. Call after each expansion.
    fn end_stuck_probation(&mut self, expanded: i64) {
        if self.stuck_active && expanded == self.stuck_probation && self.stuck_pruned == 0 && self.stuck_raised == 0 {
            self.stuck_active = false;
        }
    }

    fn layout_for(&mut self) -> Arc<WorkHeuristic> {
        // Most moves are a fish swimming, which leaves the items where they
        // were - so before hashing, check against the last layout.
        let mut scratch = std::mem::take(&mut self.layout_scratch);
        self.write_layout(&mut scratch);
        if let Some(last) = &self.last_layout
            && scratch == self.last_layout_bytes
        {
            let last = Arc::clone(last);
            self.layout_scratch = scratch;
            return last;
        }

        let info = match self.layouts.get(&scratch[..]) {
            Some(info) => Arc::clone(info),
            None => {
                if self.layouts.len() >= LAYOUT_CACHE_LIMIT {
                    self.layouts.clear();
                }

                let level = Arc::clone(self.room.level_arc());
                let info = Arc::new(WorkHeuristic::build(&level, &self.room, &self.reduction.walls, self.work_penalty));
                self.layouts.insert(scratch.clone().into_boxed_slice(), Arc::clone(&info));
                info
            }
        };

        self.last_layout_bytes.copy_from_slice(&scratch);
        self.last_layout = Some(Arc::clone(&info));
        self.layout_scratch = scratch;
        info
    }

    /// The cache key for the toll's tables: every item's key bytes, then one
    /// byte per unit with its alive / out / lost flags (review C1).
    fn write_layout(&self, destination: &mut [u8]) {
        for (i, &slot) in self.item_slots.iter().enumerate() {
            destination[i * 5..i * 5 + 5].copy_from_slice(&self.key[slot * 5..slot * 5 + 5]);
        }

        let offset = self.item_slots.len() * 5;
        for (u, &slot) in self.unit_slots.iter().enumerate() {
            // Flag bits of Room::write_state_key: 2 alive, 4 out, 8 lost.
            destination[offset + u] = self.key[slot * 5 + 4] & (2 | 4 | 8);
        }
    }

    /// The f the sweep has reached as a claim about the answer: only at weight
    /// 1 with no toll, where f is a true lower bound.
    fn proven_bound(&self, deepest_f: i32) -> i32 {
        if self.weight <= 1.0 && self.work_penalty <= 0 { deepest_f } else { 0 }
    }

    fn abandoned(
        &self,
        status: &str,
        expanded: i64,
        generated: i64,
        deepest_f: i32,
        stopwatch: Instant,
    ) -> SolveResult {
        SolveResult::new(
            None,
            false,
            status,
            expanded,
            generated,
            self.store.count(),
            self.proven_bound(deepest_f),
            stopwatch.elapsed(),
        )
    }

    /// Classifies the move just applied as **simple** (only the fish that made
    /// it changed, still alive and in the room), and if so records the box of
    /// cells it disturbed. Diffs the parent's wide key against the child's.
    fn classify_simple_move(&self, symbol: char, node: &mut Node) -> bool {
        let unit = self.symbol_unit[symbol as usize & 127];
        if (symbol as u32) >= 128 || unit == NO_MOVER {
            return false;
        }

        let parent_key = &self.wide;
        let child_key = &self.key;
        let moved_slot = self.slot_of_model[self.unit_model[unit as usize]] as usize;
        for n in 0..self.mobile.len() {
            if n == moved_slot {
                continue;
            }

            let offset = n * 5;
            if parent_key[offset..offset + 5] != child_key[offset..offset + 5] {
                return false; // something else moved: a push, a fall, a death
            }
        }

        // The fish's own flags must be untouched too.
        let slot = moved_slot * 5;
        if (parent_key[slot + 4] & !1) != (child_key[slot + 4] & !1) {
            return false;
        }

        let read = |key: &[u8], at: usize| i16::from_le_bytes([key[at], key[at + 1]]) as i32;
        let from_x = read(parent_key, slot);
        let from_y = read(parent_key, slot + 2);
        let to_x = read(child_key, slot);
        let to_y = read(child_key, slot + 2);

        if from_x < 0 || from_y < 0 || to_x < 0 || to_y < 0 {
            return false; // crossing the border - not a plain swim
        }

        let (min_x, min_y, max_x, max_y) = self.unit_bounds[unit as usize];
        let x0 = from_x.min(to_x) + min_x;
        let x1 = from_x.max(to_x) + max_x;
        let y0 = from_y.min(to_y) + min_y;
        let y1 = from_y.max(to_y) + max_y;

        if x0 < 0 || y0 < 0 || x1 > 255 || y1 > 255 {
            return false;
        }

        node.mover = unit;
        node.x0 = x0 as u8;
        node.y0 = y0 as u8;
        node.x1 = x1 as u8;
        node.y1 = y1 as u8;
        true
    }

    /// The sleep set for a freshly generated child: every move already explored
    /// from the same parent that is independent of the move which produced it.
    fn sleep_set_for(&self, child: &Node, done: u8) -> u8 {
        if child.mover == NO_MOVER {
            return 0; // this move disturbed more than one fish: nothing may sleep under it
        }

        let mut sleep: u8 = 0;
        for t in 0..self.symbols.len() {
            if (done as u32 & bit(t)) == 0 {
                continue;
            }

            let prev = &self.tried[t];
            if prev.mover == NO_MOVER || prev.mover == child.mover {
                continue;
            }

            let disjoint = child.x1 < prev.x0 || child.x0 > prev.x1 || child.y1 < prev.y0 || child.y0 > prev.y1;
            if disjoint {
                sleep |= bit(t) as u8;
            }
        }

        sleep
    }

    /// The pairwise rule: whether this successor is a redundant ordering of two
    /// independent simple moves, judged against the move that produced its parent.
    fn is_redundant_ordering(&self, parent: &Node, child: &Node, symbol: char) -> bool {
        if parent.mover == NO_MOVER || child.mover == NO_MOVER || parent.mover == child.mover {
            return false;
        }

        if self.symbol_rank[symbol as usize & 127] >= self.symbol_rank[parent.mv as usize & 127] {
            return false;
        }

        child.x1 < parent.x0 || child.x0 > parent.x1 || child.y1 < parent.y0 || child.y0 > parent.y1
    }

    /// Whether the current state can be discarded outright (`None`), else its
    /// heuristic: a goal failed for good, nothing can move, or something that
    /// must leave the room no longer can even with every item deleted.
    fn is_dead_end(&self) -> Option<i32> {
        if !self.room.is_solvable() || self.room.cannot_move() {
            return None;
        }

        let h = self.heuristic.estimate(&self.room);
        if h >= RelaxedDistance::UNREACHABLE { None } else { Some(h) }
    }

    /// Emits a progress line if enough time has passed. The clock is only read
    /// every 4096 expansions.
    fn report_progress(
        &self,
        options: &SolveOptions,
        stopwatch: Instant,
        expanded: i64,
        f: i32,
        next_report: &mut f64,
    ) {
        if (expanded & 0xFFF) != 0 {
            return;
        }

        let Some(progress) = &options.progress else { return };
        let elapsed = stopwatch.elapsed().as_secs_f64();
        if elapsed < *next_report {
            return;
        }

        *next_report = elapsed + options.progress_seconds;
        let mut line = format!(
            "  {:>6.0}s  f={:<4} expanded {:>12}  stored {:>12}  {:>7.0}k/s  {:>6.0} MB",
            elapsed,
            f,
            group(expanded),
            group(self.store.count() as i64),
            expanded as f64 / elapsed.max(0.001) / 1000.0,
            self.memory_bytes() as f64 / (1024.0 * 1024.0),
        );
        if let Some(lease) = &self.lease {
            line.push_str(&format!("  free {}", MemoryGuard::gb(lease.guard().last_available())));
        }

        progress(&line);
    }

    /// Open-list priority: f = g + h at weight 1, else g + round(w * h) (ties to even, as .NET).
    #[inline]
    fn priority(&self, g: i32, h: i32) -> i32 {
        if self.weight <= 1.0 { g + h } else { g + (self.weight * h as f64).round_ties_even() as i32 }
    }

    /// The moves from the start to `index`, rebuilt by replay since the store
    /// keeps no move column (solver/docs/047): from each state on the parent
    /// chain, restored from its stored key, the first symbol in order whose
    /// child has the next state's key. That is the move the search stored: of
    /// a parent's moves to one child, the first one tried sets it and later
    /// ones tie and are dropped. The reversal the search skipped is skipped
    /// here too, from the move code just replayed (tried last, as a fallback,
    /// so a replay never fails on it). Leaves the room in the
    /// final state.
    fn reconstruct(&mut self, index: usize) -> String {
        let mut chain = Vec::new();
        let mut i = index;
        while self.store.parent(i) >= 0 {
            chain.push(i);
            i = self.store.parent(i) as usize;
        }

        let mut path = String::with_capacity(chain.len());
        let mut target = vec![0u8; self.codec.compact_size()];
        let mut previous: u8 = 0;
        for &child in chain.iter().rev() {
            self.codec.decode(self.store.key(i), &mut self.wide);
            self.room.restore_mobile(&self.wide, &self.mobile);
            self.room.save_mobile(&mut self.undo, &self.mobile);
            target.copy_from_slice(self.store.key(child));
            let reversal = if self.skip_reversals { reversal_of(previous) } else { -1 };
            let mv = (0..self.symbols.len())
                .filter(|&s| s as i32 != reversal)
                .chain((reversal >= 0).then_some(reversal as usize))
                .find_map(|s| {
                    self.room.restore_mobile_from(&self.undo, &self.mobile);
                    if !self.room.apply_move(self.symbols[s]) {
                        return None;
                    }

                    self.room.write_state_key_for(&mut self.key, &self.mobile);
                    self.codec.encode(&self.key, &mut self.compact);
                    (self.compact == target).then(|| move_code(s, &self.room))
                })
                .expect("a stored state is one move from its parent");
            path.push(self.symbols[(mv & MOVE_SYMBOL) as usize]);
            previous = mv;
            i = child;
        }

        if let Some(&last) = chain.first() {
            self.codec.decode(self.store.key(last), &mut self.wide);
            self.room.restore_mobile(&self.wide, &self.mobile);
        }

        path
    }

    fn ensure_po(&mut self, index: usize) {
        if index >= self.po.len() {
            let size = (index + 1).max(1024.max(self.po.len() * 2));
            self.po.resize(size, Node::default());
        }
    }
}

/// See [`Solver::reversal`].
#[inline]
pub(crate) fn reversal_of(mv: u8) -> i32 {
    if (mv & (MADE_BY_TURN | MADE_BY_FISH_STEP)) != 0 { ((mv & MOVE_SYMBOL) ^ 1) as i32 } else { -1 }
}

/// The level's move symbols. Reversal and the move byte rely on this layout: four
/// per fish, up/down/left/right, and fewer than 64 in all.
pub(crate) fn move_symbols(level: &Level, room: &Room) -> ff_physics::Result<Vec<char>> {
    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let count = room.get_move_symbols(&mut symbols);
    symbols.truncate(count);
    for (u, unit) in level.units.iter().enumerate() {
        if count > MOVE_SYMBOL as usize + 1
            || symbols[4 * u] != unit.up
            || symbols[4 * u + 1] != unit.down
            || symbols[4 * u + 2] != unit.left
            || symbols[4 * u + 3] != unit.right
        {
            return Err(ff_physics::Error::InvalidOperation(format!("{}: unexpected move symbol layout", level.name)));
        }
    }

    Ok(symbols)
}

#[inline]
pub(crate) fn move_code(symbol: usize, room: &Room) -> u8 {
    symbol as u8
        | if !room.last_move_was_fast() {
            0
        } else if room.last_move_was_turn() {
            MADE_BY_TURN
        } else {
            MADE_BY_FISH_STEP
        }
}

/// `N0` for progress lines: thousands separated by commas.
pub(crate) fn group(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::new();
    if value < 0 {
        out.push('-');
    }

    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }

        out.push(c);
    }

    out
}
