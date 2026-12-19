//! Port of `StuckDetector.cs`: the stuck-item dead-end rule (docs/020) and the
//! stuck-wall distances it adds to the estimate (docs/021), as a shared,
//! thread-safe front end to [`StuckAnalysis`] for the main solver's serial and
//! parallel loops.
//!
//! **What it condemns.** Everything [`StuckAnalysis::mobile_with`] proves
//! immobile is scenery from here on, so its cells count as wall exactly. A
//! state is dead when a fish that has to get out (goal_escape) can no longer
//! reach any border through what is left, or a goal_out item is itself among
//! the immobile.
//!
//! **What it estimates.** The same stuck-as-wall room gives each fish a
//! distance out, a lower bound for the same reason ([`StuckDetector::evaluate`]).
//!
//! **Why it is cached per item layout.** The analysis runs with the fish
//! anywhere, so its result depends only on the items and on which fish are
//! still in play. The verdict is a pure function of the layout key, so computing
//! it twice on two threads gives the same answer, and the caching strategy
//! never changes a result: that is what keeps the parallel search identical to
//! the serial one.
//!
//! # Deviations from C#
//!
//! - C#'s `ConcurrentDictionary<byte[], Verdict>` (with a span alternate
//!   lookup) is a fixed set of [`SHARDS`] `Mutex<HashMap<Box<[u8]>, VerdictHandle>>`,
//!   picked by the layout's hash. A miss is analysed outside the lock and
//!   inserted only if still absent, as C#'s `TryAdd` (the counters count only
//!   what was added).
//! - Verdicts are [`VerdictHandle`]s: `Open` and `Dead` are plain values
//!   (static verdicts), only an analysed verdict with distance maps is an
//!   `Arc<Verdict>`. Twelve workers cloning one shared `Arc` for the common
//!   open layout fought over its reference count (solver/docs/045).
//! - `AnalysisTime` sums [`Instant`] durations (C# `Stopwatch` ticks).

use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ff_physics::{GoalKind, Level, Room};

use crate::item_symmetry::ItemSymmetry;
use crate::level_reduction::LevelReduction;
use crate::state_store::StateStore;
use crate::stuck_analysis::{ShapeTables, StuckAnalysis};

/// Layouts kept before the cache is dropped wholesale, per [`CACHE_BYTE_LIMIT`] allowed.
const CACHE_LIMIT: i64 = 1 << 18;

/// Distance-map bytes kept before the cache is dropped wholesale, unless
/// [`StuckDetector::set_cache_limit`] allows more.
pub const CACHE_BYTE_LIMIT: i64 = 256 << 20;

/// Lock shards of the shared verdict cache (a power of two).
pub const SHARDS: usize = 64;

/// A distance map's "cannot get out from here".
pub const UNREACHABLE: u16 = u16::MAX;

/// Per unit, a distance map or `None` (see [`Verdict::distance`]).
pub type DistanceMaps = Box<[Option<Box<[u16]>>]>;

type Shard = HashMap<Box<[u8]>, VerdictHandle, BuildHasherDefault<LayoutHasher>>;

/// The shared, thread-safe stuck-item rule for one level and one mobile set.
/// `Sync`: worker threads share it by reference, each with its own [`Probe`].
pub struct StuckDetector {
    level: Arc<Level>,
    walls: Vec<bool>,
    item_slots: Vec<usize>,
    unit_slots: Vec<usize>,
    unit_model: Vec<usize>,
    unit_must_leave: Vec<bool>,
    goal_out_items: Vec<usize>,
    reach: Vec<Option<UnitReach>>,
    /// Interchangeable items, as indices into the layout's item records.
    layout_classes: Vec<Vec<usize>>,
    fixed_solid: Vec<bool>,
    tables: ShapeTables,
    canonical: bool,
    layout_size: usize,

    shards: Box<[Mutex<Shard>]>,
    cached: AtomicI64,
    cached_bytes: AtomicI64,
    byte_limit: AtomicI64,
    analyses: AtomicI64,
    analysis_nanos: AtomicI64,
}

impl StuckDetector {
    /// C# `new StuckDetector(level, reduction, mobile)`. Fails only if a fresh
    /// room cannot be built (`Room::new`).
    pub fn new(level: &Arc<Level>, reduction: &LevelReduction, mobile: &[usize]) -> ff_physics::Result<StuckDetector> {
        let walls = reduction.walls.clone();
        let unit_model: Vec<usize> = level.units.iter().map(|u| u.model).collect();
        // C# Array.IndexOf: -1 when a unit is not mobile (never in practice);
        // kept as usize::MAX, which would fail loudly on use.
        let unit_slots: Vec<usize> =
            unit_model.iter().map(|&m| mobile.iter().position(|&x| x == m).unwrap_or(usize::MAX)).collect();
        let unit_must_leave: Vec<bool> =
            unit_model.iter().map(|&m| matches!(level.models[m].goal, GoalKind::Escape | GoalKind::Out)).collect();

        let is_fish = |m: usize| unit_model.contains(&m);
        let item_slots: Vec<usize> = (0..mobile.len()).filter(|&i| !is_fish(mobile[i])).collect();
        let goal_out_items: Vec<usize> =
            mobile.iter().copied().filter(|&m| !is_fish(m) && level.models[m].goal == GoalKind::Out).collect();

        let reach = (0..unit_model.len())
            .map(|u| if unit_must_leave[u] { Some(UnitReach::build(level, &walls, unit_model[u])) } else { None })
            .collect();

        // Models that can never move stand where the level put them in every
        // state, so their cells are worked out once, on a fresh room.
        let fixed_solid = StuckAnalysis::fixed_solid(level, &Room::new(Arc::clone(level))?);

        // Interchangeable items (docs/022), re-indexed to their record in the
        // layout key, which lists items in item_slots order.
        let layout_classes = ItemSymmetry::classes(level, mobile)
            .into_iter()
            .map(|c| {
                c.into_iter().map(|slot| item_slots.iter().position(|&s| s == slot).expect("an item slot")).collect()
            })
            .collect();

        let layout_size = (item_slots.len() + unit_slots.len()) * 5;
        let shards = (0..SHARDS).map(|_| Mutex::new(Shard::default())).collect();
        Ok(StuckDetector {
            level: Arc::clone(level),
            walls,
            item_slots,
            unit_slots,
            unit_model,
            unit_must_leave,
            goal_out_items,
            reach,
            layout_classes,
            fixed_solid,
            tables: ShapeTables::new(level),
            canonical: false,
            layout_size,
            shards,
            cached: AtomicI64::new(0),
            cached_bytes: AtomicI64::new(0),
            byte_limit: AtomicI64::new(CACHE_BYTE_LIMIT),
            analyses: AtomicI64::new(0),
            analysis_nanos: AtomicI64::new(0),
        })
    }

    /// Whether layout keys sort interchangeable items' records, so that layouts
    /// differing only in which identical item stands where share a verdict
    /// (docs/022). Set once per search, before it starts.
    pub fn canonical(&self) -> bool {
        self.canonical
    }

    pub fn set_canonical(&mut self, canonical: bool) {
        self.canonical = canonical;
    }

    /// Bytes of an item-layout key (see [`write_layout`](Self::write_layout)).
    pub fn layout_size(&self) -> usize {
        self.layout_size
    }

    /// Layouts analysed so far (cache misses), for diagnostics.
    pub fn analyses(&self) -> i64 {
        self.analyses.load(Ordering::Relaxed)
    }

    /// Time spent analysing, summed over threads, for diagnostics.
    pub fn analysis_time(&self) -> Duration {
        Duration::from_nanos(self.analysis_nanos.load(Ordering::Relaxed).max(0) as u64)
    }

    /// Per-thread scratch and a two-entry front for the shared cache.
    pub fn new_probe(&self) -> Probe {
        Probe::new(self.layout_size)
    }

    /// Drops the cache once it is full. Call only while no other thread is using the detector.
    pub fn trim_if_full(&self) {
        if self.is_full() {
            self.drop_all();
        }
    }

    /// Whether [`trim_if_full`](Self::trim_if_full) would drop the cache.
    pub fn is_full(&self) -> bool {
        let limit = self.byte_limit.load(Ordering::Relaxed);
        self.cached.load(Ordering::Relaxed) >= limit / (CACHE_BYTE_LIMIT / CACHE_LIMIT)
            || self.cached_bytes.load(Ordering::Relaxed) >= limit
    }

    /// Distance-map bytes the cache may hold from now on. It changes the speed only: a
    /// verdict that was dropped is worked out again.
    pub fn set_cache_limit(&self, bytes: i64) {
        self.byte_limit.store(bytes, Ordering::Relaxed);
    }

    /// Distance-map bytes the cache holds.
    pub fn cached_bytes(&self) -> i64 {
        self.cached_bytes.load(Ordering::Relaxed)
    }

    pub fn clear(&self) {
        self.drop_all();
        self.analyses.store(0, Ordering::Relaxed);
        self.analysis_nanos.store(0, Ordering::Relaxed);
    }

    fn drop_all(&self) {
        for shard in self.shards.iter() {
            lock(shard).clear();
        }

        self.cached.store(0, Ordering::Relaxed);
        self.cached_bytes.store(0, Ordering::Relaxed);
    }

    /// Whether the state in `room`, whose state key is `key`, can no longer be
    /// solved because of something stuck. Thread-safe as long as each thread
    /// brings its own room and probe.
    pub fn no_way_out(&self, room: &Room, key: &[u8], probe: &mut Probe) -> bool {
        let verdict = self.verdict_for(room, key, probe);
        self.evaluate(&verdict, room, 0, true) < 0
    }

    /// The verdict for the layout of the state in `room`, to be reused through
    /// [`evaluate`](Self::evaluate) for states sharing that layout - the
    /// children an expansion produces by fast-path moves, which change nothing
    /// but the fish.
    pub fn layout_verdict(&self, room: &Room, key: &[u8], probe: &mut Probe) -> VerdictHandle {
        self.verdict_for(room, key, probe)
    }

    /// What a layout's verdict says about one state of it: -1 if it is dead,
    /// otherwise the admissible estimate `h` raised to the fish's distances out
    /// with everything stuck counted as wall (docs/021). `use_distances` false
    /// keeps only the dead-end half: the result is then -1 or `h`.
    pub fn evaluate(&self, verdict: &Verdict, room: &Room, h: i32, use_distances: bool) -> i32 {
        if verdict.layout_dead {
            return -1;
        }

        let Some(distance) = &verdict.distance else {
            return h;
        };

        let w = self.level.width;
        let height = self.level.height;
        let mut fish_total = 0;
        for u in 0..self.unit_model.len() {
            // Only a fish that has to leave can be stranded, and only it counts
            // toward the estimate. On the world-final levels both fish are
            // goal_alive and a walled-in fish is fine (C7).
            if !self.unit_must_leave[u] {
                continue;
            }

            let Some(map) = &distance[u] else { continue };
            let s = room.state(self.unit_model[u]);
            let (x, y) = (s.x as i32, s.y as i32);
            if s.is_out || !s.is_alive || (x as u32) >= (w as u32) || (y as u32) >= (height as u32) {
                // Out, or already crossing the border: on its way out for free.
                continue;
            }

            let d = map[(((y * w) + x) * 2 + if s.is_left { 0 } else { 1 }) as usize];
            if d == UNREACHABLE {
                return -1;
            }

            fish_total += d as i32;
        }

        // Every fish distance here is at least its walls-only one (more walls),
        // so this can only raise the fish half of h; the item half is untouched.
        if use_distances { h.max(fish_total) } else { h }
    }

    fn verdict_for(&self, room: &Room, key: &[u8], probe: &mut Probe) -> VerdictHandle {
        // Most moves are a fish swimming, which leaves the items exactly where
        // they were: siblings of one expansion nearly all share their parent's
        // layout, and a push child sits between them. Two entries catch both.
        let mut layout = std::mem::take(&mut probe.scratch);
        self.write_layout(key, &mut layout);
        let found = probe.front(&layout);
        let verdict = match found {
            Some(verdict) => verdict,
            None => {
                let verdict = self.shared(room, &layout);
                probe.push(&layout, verdict.clone());
                verdict
            }
        };

        probe.scratch = layout;
        verdict
    }

    /// The shared cache's verdict for `layout`, analysing it on a miss.
    fn shared(&self, room: &Room, layout: &[u8]) -> VerdictHandle {
        // Bits 16+ pick the shard; the map's own hasher uses the low bits.
        let shard = &self.shards[(StateStore::hash(layout) >> 16) as usize & (SHARDS - 1)];
        if let Some(verdict) = lock(shard).get(layout) {
            return verdict.clone();
        }

        let started = Instant::now();
        let verdict = self.analyse(room);
        self.analysis_nanos.fetch_add(started.elapsed().as_nanos() as i64, Ordering::Relaxed);
        self.analyses.fetch_add(1, Ordering::Relaxed);

        let mut map = lock(shard);
        if !map.contains_key(layout) {
            map.insert(layout.into(), verdict.clone());
            self.cached.fetch_add(1, Ordering::Relaxed);
            self.cached_bytes.fetch_add(verdict.bytes, Ordering::Relaxed);
        }

        verdict
    }

    /// The layout key: every item's state-key bytes, then five bytes per unit -
    /// its alive / out / lost flags (review C1), and its position only if it is
    /// dead. A living fish's position stays out: the analysis holds wherever it
    /// stands. A dead one is an item to the analysis, so its position is part
    /// of the layout (docs/020).
    pub fn write_layout(&self, key: &[u8], destination: &mut [u8]) {
        for (i, &slot) in self.item_slots.iter().enumerate() {
            destination[i * 5..i * 5 + 5].copy_from_slice(&key[slot * 5..slot * 5 + 5]);
        }

        if self.canonical {
            // As StateKeyCodec: check, and insertion-sort only what is out of order.
            for members in &self.layout_classes {
                let mut previous = record(destination, members[0]);
                let mut i = 1;
                while i < members.len() {
                    let v = record(destination, members[i]);
                    if v < previous {
                        break;
                    }

                    previous = v;
                    i += 1;
                }

                while i < members.len() {
                    let v = record(destination, members[i]);
                    let mut j = i as isize - 1;
                    while j >= 0 && record(destination, members[j as usize]) > v {
                        let r = record(destination, members[j as usize]);
                        set_record(destination, members[(j + 1) as usize], r);
                        j -= 1;
                    }

                    set_record(destination, members[(j + 1) as usize], v);
                    i += 1;
                }
            }
        }

        let offset = self.item_slots.len() * 5;
        for (u, &unit_slot) in self.unit_slots.iter().enumerate() {
            let slot = unit_slot * 5;
            let unit = &mut destination[offset + u * 5..offset + u * 5 + 5];

            // Flag bits of Room::write_state_key: 2 alive, 4 out, 8 lost.
            let flags = key[slot + 4] & (2 | 4 | 8);
            if flags & 2 == 0 {
                unit[..4].copy_from_slice(&key[slot..slot + 4]);
            } else {
                unit[..4].fill(0);
            }

            unit[4] = flags;
        }
    }

    fn analyse(&self, room: &Room) -> VerdictHandle {
        let level = &*self.level;
        let (mobile, mut solid) = StuckAnalysis::mobile_with(level, room, true, &self.tables, Some(&self.fixed_solid));

        for &item in &self.goal_out_items {
            if !mobile[item] && !room.state(item).is_out {
                return VerdictHandle::Dead;
            }
        }

        // A model frozen at the opening position is frozen in every state
        // reachable from it, so the two solid sets can be unioned. They are not
        // otherwise comparable: an item resting on a fish is mobile here and was
        // not at the start.
        let mut extra = Vec::new();
        for c in 0..solid.len() {
            if solid[c] && !self.walls[c] {
                extra.push(c as i32);
            }

            solid[c] |= self.walls[c];
        }

        if extra.is_empty() {
            // Nothing stuck beyond the walls the level started with: the fish's
            // reach is the walls-only one, whose dead ends the heuristic already
            // rejects. Nothing to add.
            return VerdictHandle::Open;
        }

        let mut distance: Vec<Option<Box<[u16]>>> = vec![None; self.unit_model.len()];
        let mut any = false;
        for u in 0..self.unit_model.len() {
            let s = room.state(self.unit_model[u]);
            if !self.unit_must_leave[u] || s.is_out || !s.is_alive {
                continue;
            }

            let reach = self.reach[u].as_ref().expect("a unit that must leave has its reach");
            distance[u] = Some(reach.distance_out(level, &solid, &extra));
            any = true;
        }

        if any {
            VerdictHandle::Analysed(Arc::new(Verdict::new(false, Some(distance.into_boxed_slice()))))
        } else {
            VerdictHandle::Open
        }
    }
}

fn lock(shard: &Mutex<Shard>) -> MutexGuard<'_, Shard> {
    // A panic while holding the lock leaves only cached verdicts behind.
    shard.lock().unwrap_or_else(|e| e.into_inner())
}

fn record(layout: &[u8], index: usize) -> u64 {
    let rec = &layout[index * 5..index * 5 + 5];
    ((rec[0] as u64) << 32) | ((rec[1] as u64) << 24) | ((rec[2] as u64) << 16) | ((rec[3] as u64) << 8) | rec[4] as u64
}

fn set_record(layout: &mut [u8], index: usize, value: u64) {
    let rec = &mut layout[index * 5..index * 5 + 5];
    rec[0] = (value >> 32) as u8;
    rec[1] = (value >> 24) as u8;
    rec[2] = (value >> 16) as u8;
    rec[3] = (value >> 8) as u8;
    rec[4] = value as u8;
}

/// `StuckAnalysis::can_still_leave` for one fish, with everything that depends
/// only on the walls worked out once per level: where the fish's shape fits
/// among the walls, and which of those anchors touch an edge.
struct UnitReach {
    model: usize,
    mark_x: Box<[i8]>,
    mark_y: Box<[i8]>,
    fits_walls: Vec<bool>,
    edge_anchors: Vec<i32>,
}

impl UnitReach {
    fn build(level: &Level, walls: &[bool], model: usize) -> UnitReach {
        let (w, h) = (level.width, level.height);
        let shape = &level.models[model].shape;
        let mut fits = vec![false; (w * h) as usize];
        let mut edge = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if !StuckAnalysis::fits(level, model, walls, x, y) {
                    continue;
                }

                fits[(y * w + x) as usize] = true;
                let mut touches = false;
                for m in 0..shape.mark_x.len() {
                    let cx = x + shape.mark_x[m] as i32;
                    let cy = y + shape.mark_y[m] as i32;
                    touches |= cx == 0 || cy == 0 || cx == w - 1 || cy == h - 1;
                }

                if touches {
                    edge.push(y * w + x);
                }
            }
        }

        UnitReach {
            model,
            mark_x: shape.mark_x.clone(),
            mark_y: shape.mark_y.clone(),
            fits_walls: fits,
            edge_anchors: edge,
        }
    }

    /// Moves this fish needs to get out of the room from every (anchor,
    /// facing), with `solid` as wall - the walls plus `extra`, the cells stuck
    /// for good. Same relaxation as `RelaxedDistance::to_exit` for a fish.
    fn distance_out(&self, level: &Level, solid: &[bool], extra: &[i32]) -> Box<[u16]> {
        let (w, h) = (level.width, level.height);

        // Fits(solid) = fits among the walls and covers no newly stuck cell.
        let mut blocked = vec![false; (w * h) as usize];
        for &cell in extra {
            let (cx, cy) = (cell % w, cell / w);
            for m in 0..self.mark_x.len() {
                let ax = cx - self.mark_x[m] as i32;
                let ay = cy - self.mark_y[m] as i32;
                if (ax as u32) < (w as u32) && (ay as u32) < (h as u32) {
                    blocked[(ay * w + ax) as usize] = true;
                }
            }
        }

        // Indexed (cell * 2 + facing), facing 0 = left. Breadth first from the
        // ways out, walking moves backwards: all of them cost one.
        let mut distance = vec![UNREACHABLE; (w * h * 2) as usize].into_boxed_slice();
        let mut queue: VecDeque<i32> = VecDeque::new();
        for &anchor in &self.edge_anchors {
            if !blocked[anchor as usize] && StuckAnalysis::can_leave(level, self.model, solid, anchor % w, anchor / w) {
                distance[(anchor * 2) as usize] = 0;
                distance[(anchor * 2 + 1) as usize] = 0;
                queue.push_back(anchor * 2);
                queue.push_back(anchor * 2 + 1);
            }
        }

        while let Some(node) = queue.pop_front() {
            let cell = node >> 1;
            let facing = node & 1;
            let (x, y) = (cell % w, cell / w);
            let next = (distance[node as usize] as i32 + 1).min(UNREACHABLE as i32 - 1) as u16;

            let mut relax = |c: i32, f: i32| {
                let n = (c * 2 + f) as usize;
                if distance[n] != UNREACHABLE || !self.fits_walls[c as usize] || blocked[c as usize] {
                    return;
                }

                distance[n] = next;
                queue.push_back(n as i32);
            };

            if y < h - 1 {
                relax(cell + w, facing); // came from below, moved up
            }
            if y > 0 {
                relax(cell - w, facing); // came from above, moved down
            }
            if facing == 0 && x < w - 1 {
                relax(cell + 1, 0); // moved left while facing left
            }
            if facing == 1 && x > 0 {
                relax(cell - 1, 1); // moved right while facing right
            }
            relax(cell, facing ^ 1); // turned to face this way
        }

        distance
    }
}

/// A verdict as the cache hands it out: the two common outcomes by value, an
/// analysed one shared. Dereferences to the [`Verdict`].
#[derive(Clone, Debug)]
pub enum VerdictHandle {
    /// Nothing stuck beyond the opening walls.
    Open,
    /// No solution from any state with this layout.
    Dead,
    /// Distance maps with something stuck as wall.
    Analysed(Arc<Verdict>),
}

static OPEN: Verdict = Verdict { layout_dead: false, distance: None, bytes: 0 };
static DEAD: Verdict = Verdict { layout_dead: true, distance: None, bytes: 0 };

impl std::ops::Deref for VerdictHandle {
    type Target = Verdict;

    #[inline]
    fn deref(&self) -> &Verdict {
        match self {
            VerdictHandle::Open => &OPEN,
            VerdictHandle::Dead => &DEAD,
            VerdictHandle::Analysed(verdict) => verdict,
        }
    }
}

/// What one item layout implies, whatever the fish do.
#[derive(Debug)]
pub struct Verdict {
    layout_dead: bool,
    distance: Option<DistanceMaps>,
    bytes: i64,
}

impl Verdict {
    fn new(layout_dead: bool, distance: Option<DistanceMaps>) -> Verdict {
        let bytes =
            distance.as_ref().map_or(0, |d| d.iter().map(|m| m.as_ref().map_or(0, |m| m.len() as i64 * 2)).sum());
        Verdict { layout_dead, distance, bytes }
    }

    /// No solution from any state with this layout.
    pub fn layout_dead(&self) -> bool {
        self.layout_dead
    }

    /// Per unit, moves out of the room from each (anchor, facing) with
    /// everything stuck as wall ([`UNREACHABLE`]: never); `None` where nothing
    /// is stuck beyond the opening walls.
    pub fn distance(&self) -> Option<&[Option<Box<[u16]>>]> {
        self.distance.as_deref()
    }

    /// Bytes the distance maps take, for the cache's budget.
    pub fn bytes(&self) -> i64 {
        self.bytes
    }
}

/// Per-thread scratch and a two-entry front for the shared cache.
#[derive(Debug)]
pub struct Probe {
    scratch: Vec<u8>,
    bytes0: Option<Vec<u8>>,
    bytes1: Option<Vec<u8>>,
    verdict0: Option<VerdictHandle>,
    verdict1: Option<VerdictHandle>,
}

impl Probe {
    fn new(size: usize) -> Probe {
        Probe { scratch: vec![0; size], bytes0: None, bytes1: None, verdict0: None, verdict1: None }
    }

    /// The front's verdict for `layout`, moving a second-entry hit to the front.
    fn front(&mut self, layout: &[u8]) -> Option<VerdictHandle> {
        if self.bytes0.as_deref() == Some(layout) {
            return self.verdict0.clone();
        }

        if self.bytes1.as_deref() == Some(layout) {
            std::mem::swap(&mut self.bytes0, &mut self.bytes1);
            std::mem::swap(&mut self.verdict0, &mut self.verdict1);
            return self.verdict0.clone();
        }

        None
    }

    fn push(&mut self, layout: &[u8], verdict: VerdictHandle) {
        // Reuse the evicted entry's buffer rather than allocating.
        let mut buffer = self.bytes1.take().unwrap_or_else(|| vec![0; layout.len()]);
        buffer.copy_from_slice(layout);
        self.bytes1 = self.bytes0.take();
        self.verdict1 = self.verdict0.take();
        self.bytes0 = Some(buffer);
        self.verdict0 = Some(verdict);
    }

    pub fn reset(&mut self) {
        self.bytes0 = None;
        self.bytes1 = None;
        self.verdict0 = None;
        self.verdict1 = None;
    }
}

/// Hasher for layout keys: the bytes through [`StateStore::hash`]'s mixing
/// (C# hashes them with `HashCode.AddBytes`; the hash only places entries).
#[derive(Default)]
struct LayoutHasher {
    hash: u64,
}

impl Hasher for LayoutHasher {
    fn finish(&self) -> u64 {
        // Spread the 31-bit hash over all 64 bits: hashbrown takes its control
        // byte from the top seven.
        self.hash.wrapping_mul(0x9E3779B97F4A7C15)
    }

    fn write(&mut self, bytes: &[u8]) {
        self.hash ^= StateStore::hash(bytes) as u64;
    }

    fn write_usize(&mut self, _length: usize) {
        // The slice length prefix: every layout of a detector has the same size.
    }
}
