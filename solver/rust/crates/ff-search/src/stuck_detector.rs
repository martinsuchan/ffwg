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
//!   lookup) is a fixed set of [`SHARDS`] mutexes, picked by the layout's hash. A
//!   miss is analysed outside the lock and inserted only if still absent, as C#'s
//!   `TryAdd`.
//! - Layouts with the same things stuck share one distance map (solver/docs/055):
//!   steel's 433 thousand maps are 1,215 different ones. A map has an entry only where
//!   the fish fits among the walls.
//! - A layout remembers the number of its map, not an `Arc`: workers cloning one shared
//!   `Arc` fight over its reference count (solver/docs/045).
//! - C# drops the cache as a whole when it is full. Here each shard has two generations,
//!   and the layouts not asked for since the last change of generation go.
//! - `AnalysisTime` sums [`Instant`] durations (C# `Stopwatch` ticks).

use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use ff_physics::{GoalKind, Level, Room};

use crate::item_symmetry::ItemSymmetry;
use crate::level_reduction::LevelReduction;
use crate::state_store::StateStore;
use crate::stuck_analysis::{ShapeTables, StuckAnalysis};

/// Bytes the cache may take, unless [`StuckDetector::set_cache_limit`] allows more.
pub const CACHE_BYTE_LIMIT: i64 = 256 << 20;

/// What a layout takes besides its key: the key's pointer, the verdict, its part of the
/// hash table's free slots, and what the allocator adds.
const ENTRY_BYTES: i64 = 80;

/// Shared maps are never dropped, so they get at most half of the cache, and no more than
/// this. Layouts with a map that came too late keep it themselves.
const MOST_MAP_BYTES: i64 = 512 << 20;

/// Lock shards of the shared verdict cache (a power of two).
pub const SHARDS: usize = 64;

/// A distance map's "cannot get out from here".
pub const UNREACHABLE: u16 = u16::MAX;

/// Moves out of the room from each (place, facing), for one fish after the other
/// ([`UnitReach::entry`]), with something stuck as wall. [`UNREACHABLE`]: never.
type DistanceMap = [u16];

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
    maps: SharedMaps,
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

        let mut entries = 0;
        let reach = (0..unit_model.len())
            .map(|u| {
                unit_must_leave[u].then(|| {
                    let reach = UnitReach::build(level, &walls, unit_model[u], entries);
                    entries += reach.places.len() * 2;
                    reach
                })
            })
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
            maps: SharedMaps::new(),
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

    /// Bytes the cache may hold from now on, once something is added to it or
    /// [`trim`](Self::trim) is called. It changes the speed only: a verdict that was
    /// dropped is worked out again.
    pub fn set_cache_limit(&self, bytes: i64) {
        self.byte_limit.store(bytes, Ordering::Relaxed);
    }

    /// Drops the layouts not asked for lately until the rest keeps to the limit.
    pub fn trim(&self) {
        let generation = self.generation_bytes();
        for shard in self.shards.iter() {
            let mut shard = lock(shard);
            while shard.young.bytes + shard.old.bytes > 2 * generation {
                shard.age();
            }
        }
    }

    /// Bytes the cache holds.
    pub fn cached_bytes(&self) -> i64 {
        let layouts = |shard: &Mutex<Shard>| {
            let shard = lock(shard);
            shard.young.bytes + shard.old.bytes
        };
        self.maps.bytes() + self.shards.iter().map(layouts).sum::<i64>()
    }

    /// Distance maps that layouts share, so far.
    pub fn shared_maps(&self) -> usize {
        self.maps.len()
    }

    /// Forgets all layouts. The shared maps stay: they depend on the level alone.
    pub fn clear(&self) {
        for shard in self.shards.iter() {
            *lock(shard) = Shard::default();
        }

        self.analyses.store(0, Ordering::Relaxed);
        self.analysis_nanos.store(0, Ordering::Relaxed);
    }

    /// What one generation of one shard may take.
    fn generation_bytes(&self) -> i64 {
        let limit = self.byte_limit.load(Ordering::Relaxed);
        (limit - self.maps.bytes()).max(0) / (2 * SHARDS as i64)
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
    pub fn layout_verdict(&self, room: &Room, key: &[u8], probe: &mut Probe) -> Verdict {
        self.verdict_for(room, key, probe)
    }

    /// What a layout's verdict says about one state of it: -1 if it is dead,
    /// otherwise the admissible estimate `h` raised to the fish's distances out
    /// with everything stuck counted as wall (docs/021). `use_distances` false
    /// keeps only the dead-end half: the result is then -1 or `h`.
    pub fn evaluate(&self, verdict: &Verdict, room: &Room, h: i32, use_distances: bool) -> i32 {
        let map = match verdict {
            Verdict::Open => return h,
            Verdict::Dead => return -1,
            Verdict::Shared(map) => self.maps.get(*map),
            Verdict::Own(map) => map,
        };

        let w = self.level.width;
        let height = self.level.height;
        let mut fish_total = 0;
        for u in 0..self.unit_model.len() {
            // Only a fish that has to leave can be stranded, and only it counts
            // toward the estimate. On the world-final levels both fish are
            // goal_alive and a walled-in fish is fine (C7).
            let Some(reach) = &self.reach[u] else { continue };
            let s = room.state(self.unit_model[u]);
            let (x, y) = (s.x as i32, s.y as i32);
            if s.is_out || !s.is_alive || (x as u32) >= (w as u32) || (y as u32) >= (height as u32) {
                // Out, or already crossing the border: on its way out for free.
                continue;
            }

            let d = reach.entry(y * w + x, s.is_left).map_or(UNREACHABLE, |e| map[e]);
            if d == UNREACHABLE {
                return -1;
            }

            fish_total += d as i32;
        }

        // Every fish distance here is at least its walls-only one (more walls),
        // so this can only raise the fish half of h; the item half is untouched.
        if use_distances { h.max(fish_total) } else { h }
    }

    fn verdict_for(&self, room: &Room, key: &[u8], probe: &mut Probe) -> Verdict {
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
    fn shared(&self, room: &Room, layout: &[u8]) -> Verdict {
        // Bits 16+ pick the shard; the map's own hasher uses the low bits.
        let shard = &self.shards[(StateStore::hash(layout) >> 16) as usize & (SHARDS - 1)];
        if let Some(verdict) = lock(shard).find(layout) {
            return verdict;
        }

        let started = Instant::now();
        let verdict = self.analyse(room);
        self.analysis_nanos.fetch_add(started.elapsed().as_nanos() as i64, Ordering::Relaxed);
        self.analyses.fetch_add(1, Ordering::Relaxed);

        let generation = self.generation_bytes();
        // Freed only after the lock is.
        let _dropped = lock(shard).add(layout, &verdict, generation);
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

    fn analyse(&self, room: &Room) -> Verdict {
        let level = &*self.level;
        let (mobile, mut solid) = StuckAnalysis::mobile_with(level, room, true, &self.tables, Some(&self.fixed_solid));

        for &item in &self.goal_out_items {
            if !mobile[item] && !room.state(item).is_out {
                return Verdict::Dead;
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
            return Verdict::Open;
        }

        let leaves = |u: usize| {
            let s = room.state(self.unit_model[u]);
            self.unit_must_leave[u] && !s.is_out && s.is_alive
        };
        if !(0..self.unit_model.len()).any(leaves) {
            return Verdict::Open;
        }

        // The map covers every fish that has to leave, also one that is gone already.
        // So it depends on nothing but the cells stuck.
        if let Some(map) = self.maps.find(&extra) {
            return Verdict::Shared(map);
        }

        let mut map = Vec::new();
        for reach in self.reach.iter().flatten() {
            reach.distances_out(level, &solid, &extra, &mut map);
        }

        let most = (self.byte_limit.load(Ordering::Relaxed) / 2).min(MOST_MAP_BYTES);
        match self.maps.add(&extra, map, most) {
            Ok(number) => Verdict::Shared(number),
            Err(map) => Verdict::Own(map.into()),
        }
    }
}

/// Distance maps by number. A map is never moved or dropped, so that reading one takes
/// neither a lock nor a reference count.
struct SharedMaps {
    /// [`MAPS_PER_CHUNK`] maps each, made when the first of them is added.
    chunks: Box<[OnceLock<MapChunk>]>,
    /// The cells stuck, and the number of the map for them.
    numbers: Mutex<HashMap<Box<[i32]>, u32>>,
    bytes: AtomicI64,
}

type MapChunk = Box<[OnceLock<Box<DistanceMap>>]>;

const MAP_CHUNKS: usize = 256;
const MAPS_PER_CHUNK: usize = 1024;

impl SharedMaps {
    fn new() -> SharedMaps {
        SharedMaps {
            chunks: (0..MAP_CHUNKS).map(|_| OnceLock::new()).collect(),
            numbers: Mutex::default(),
            bytes: AtomicI64::new(0),
        }
    }

    fn bytes(&self) -> i64 {
        self.bytes.load(Ordering::Relaxed)
    }

    fn len(&self) -> usize {
        lock(&self.numbers).len()
    }

    #[inline]
    fn get(&self, number: u32) -> &DistanceMap {
        let i = number as usize;
        self.chunks[i / MAPS_PER_CHUNK]
            .get()
            .and_then(|chunk| chunk[i % MAPS_PER_CHUNK].get())
            .expect("a number is given out after its map is stored")
    }

    fn find(&self, stuck: &[i32]) -> Option<u32> {
        lock(&self.numbers).get(stuck).copied()
    }

    /// Stores a map and returns its number, or gives it back if all maps together would
    /// then take more than `most` bytes.
    fn add(&self, stuck: &[i32], map: Vec<u16>, most: i64) -> Result<u32, Vec<u16>> {
        let mut numbers = lock(&self.numbers);
        if let Some(&number) = numbers.get(stuck) {
            // Another thread worked it out at the same time.
            return Ok(number);
        }

        let number = numbers.len();
        let bytes = (size_of_val(&map[..]) + size_of_val(stuck)) as i64 + ENTRY_BYTES;
        if number == MAP_CHUNKS * MAPS_PER_CHUNK || self.bytes() + bytes > most {
            return Err(map);
        }

        let chunk =
            self.chunks[number / MAPS_PER_CHUNK].get_or_init(|| (0..MAPS_PER_CHUNK).map(|_| OnceLock::new()).collect());
        chunk[number % MAPS_PER_CHUNK].set(map.into()).expect("a new number");
        numbers.insert(stuck.into(), number as u32);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        Ok(number as u32)
    }
}

/// Part of the layouts whose verdicts are known. Those asked for since the last change of
/// generation are the young ones; the next change drops the others.
#[derive(Default)]
struct Shard {
    young: Generation,
    old: Generation,
}

#[derive(Default)]
struct Generation {
    verdicts: HashMap<Box<[u8]>, Verdict, BuildHasherDefault<LayoutHasher>>,
    bytes: i64,
}

impl Shard {
    fn find(&mut self, layout: &[u8]) -> Option<Verdict> {
        if let Some(verdict) = self.young.verdicts.get(layout) {
            return Some(verdict.clone());
        }

        // Back to the young. The next `add` sees to it that they do not get too many.
        let (layout, verdict) = self.old.verdicts.remove_entry(layout)?;
        let bytes = entry_bytes(&layout, &verdict);
        self.old.bytes -= bytes;
        self.young.bytes += bytes;
        self.young.verdicts.insert(layout, verdict.clone());
        Some(verdict)
    }

    /// Adds a verdict if it is not there, and returns what had to go for it. `generation`
    /// is what either generation may take.
    fn add(&mut self, layout: &[u8], verdict: &Verdict, generation: i64) -> Option<Generation> {
        let bytes = entry_bytes(layout, verdict);
        if bytes > generation || self.young.verdicts.contains_key(layout) {
            return None;
        }

        let dropped = (self.young.bytes + bytes > generation).then(|| self.age());
        self.young.verdicts.insert(layout.into(), verdict.clone());
        self.young.bytes += bytes;
        dropped
    }

    /// Makes the young ones old and returns the old ones.
    fn age(&mut self) -> Generation {
        std::mem::replace(&mut self.old, std::mem::take(&mut self.young))
    }
}

fn entry_bytes(layout: &[u8], verdict: &Verdict) -> i64 {
    let own = if let Verdict::Own(map) = verdict { size_of_val(&map[..]) } else { 0 };
    (layout.len() + own) as i64 + ENTRY_BYTES
}

fn lock<T>(cache: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while holding the lock leaves only cached verdicts behind.
    cache.lock().unwrap_or_else(|e| e.into_inner())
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
    /// The cells where the fish fits among the walls, and for every cell its position
    /// there or [`NO_PLACE`].
    places: Vec<i32>,
    place_of: Vec<u32>,
    /// Where the entries of this fish start in a [`DistanceMap`].
    start: usize,
    edge_anchors: Vec<i32>,
}

const NO_PLACE: u32 = u32::MAX;

impl UnitReach {
    fn build(level: &Level, walls: &[bool], model: usize, start: usize) -> UnitReach {
        let (w, h) = (level.width, level.height);
        let shape = &level.models[model].shape;
        let mut places = Vec::new();
        let mut place_of = vec![NO_PLACE; (w * h) as usize];
        let mut edge = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if !StuckAnalysis::fits(level, model, walls, x, y) {
                    continue;
                }

                place_of[(y * w + x) as usize] = places.len() as u32;
                places.push(y * w + x);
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
            places,
            place_of,
            start,
            edge_anchors: edge,
        }
    }

    /// The entry of a [`DistanceMap`] for this fish at a cell; `None` if it does not fit
    /// there.
    #[inline]
    fn entry(&self, cell: i32, is_left: bool) -> Option<usize> {
        let place = self.place_of[cell as usize];
        (place != NO_PLACE).then(|| self.start + place as usize * 2 + usize::from(!is_left))
    }

    /// Adds to `map` the moves this fish needs to get out of the room from every (place,
    /// facing), with `solid` as wall - the walls plus `extra`, the cells stuck
    /// for good. Same relaxation as `RelaxedDistance::to_exit` for a fish.
    fn distances_out(&self, level: &Level, solid: &[bool], extra: &[i32], map: &mut Vec<u16>) {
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
        let mut distance = vec![UNREACHABLE; (w * h * 2) as usize];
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
                if distance[n] != UNREACHABLE || self.place_of[c as usize] == NO_PLACE || blocked[c as usize] {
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

        assert!(map.len() == self.start, "stuck-item rule: the maps of the fish are out of order");
        map.extend(self.places.iter().flat_map(|&c| [distance[c as usize * 2], distance[c as usize * 2 + 1]]));
    }
}

/// What one item layout implies, whatever the fish do. [`StuckDetector::evaluate`] reads it.
#[derive(Clone, Debug)]
pub enum Verdict {
    /// Nothing stuck beyond the opening walls.
    Open,
    /// No solution from any state with this layout.
    Dead,
    /// Something is stuck. The number of the distance map with it as wall, which other
    /// layouts share.
    Shared(u32),
    /// The same for a map there was no room to share.
    Own(Arc<DistanceMap>),
}

/// Per-thread scratch and a two-entry front for the shared cache.
#[derive(Debug)]
pub struct Probe {
    scratch: Vec<u8>,
    bytes0: Option<Vec<u8>>,
    bytes1: Option<Vec<u8>>,
    verdict0: Option<Verdict>,
    verdict1: Option<Verdict>,
}

impl Probe {
    fn new(size: usize) -> Probe {
        Probe { scratch: vec![0; size], bytes0: None, bytes1: None, verdict0: None, verdict1: None }
    }

    /// The front's verdict for `layout`, moving a second-entry hit to the front.
    fn front(&mut self, layout: &[u8]) -> Option<Verdict> {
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

    fn push(&mut self, layout: &[u8], verdict: Verdict) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(i: u32) -> [u8; 4] {
        i.to_le_bytes()
    }

    #[test]
    fn a_full_shard_drops_what_was_not_asked_for() {
        let mut shard = Shard::default();
        let bytes = entry_bytes(&layout(0), &Verdict::Open);
        let room = 4 * bytes;
        for i in 0..4 {
            assert!(shard.add(&layout(i), &Verdict::Open, room).is_none());
            assert!(shard.add(&layout(i), &Verdict::Dead, room).is_none(), "{i} is there already");
        }
        assert_eq!(shard.young.bytes, room);

        // The fifth makes the first four old. Two of them are asked for and stay.
        assert_eq!(shard.add(&layout(4), &Verdict::Dead, room).unwrap().bytes, 0);
        assert!(matches!(shard.find(&layout(1)), Some(Verdict::Open)));
        assert!(matches!(shard.find(&layout(3)), Some(Verdict::Open)));
        assert_eq!((shard.young.bytes, shard.old.bytes), (3 * bytes, 2 * bytes));
        shard.add(&layout(5), &Verdict::Open, room);
        let dropped = shard.add(&layout(6), &Verdict::Open, room).unwrap();
        let mut gone: Vec<_> = dropped.verdicts.into_keys().map(|k| k[0]).collect();
        gone.sort();
        assert_eq!(gone, [0, 2]);
        let there: Vec<u32> = (0..7).filter(|&i| shard.find(&layout(i)).is_some()).collect();
        assert_eq!(there, [1, 3, 4, 5, 6]);
        assert_eq!((shard.young.bytes, shard.old.bytes), (5 * bytes, 0));

        // Nothing is kept that does not fit, and it drives nothing out.
        let map = Verdict::Own(vec![0; 1000].into());
        assert!(shard.add(&layout(9), &map, room).is_none() && shard.find(&layout(9)).is_none());
    }

    #[test]
    fn equal_maps_are_stored_once() {
        let maps = SharedMaps::new();
        let one = 2 * 10 + 4 * 2 + ENTRY_BYTES;
        // More than one chunk of them, but one.
        let many = MAPS_PER_CHUNK as i32 + 5;
        let most = one * i64::from(many);
        for i in 0..many {
            assert_eq!(maps.find(&[i, 7]), None);
            assert_eq!(maps.add(&[i, 7], vec![i as u16; 10], most), Ok(i as u32));
            assert_eq!(maps.add(&[i, 7], vec![i as u16; 10], most), Ok(i as u32), "a second thread");
        }
        assert_eq!((maps.len(), maps.bytes()), (many as usize, most));
        assert_eq!(maps.add(&[-1, 7], vec![3; 10], most), Err(vec![3; 10]), "no room for another");
        for i in 0..many {
            let number = maps.find(&[i, 7]).unwrap();
            assert_eq!(maps.get(number), [i as u16; 10]);
        }
    }
}
