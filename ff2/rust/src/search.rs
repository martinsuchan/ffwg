//! Parallel A* over rooms at rest.
//!
//! States are grouped by f = moves made + moves still needed at least. All states of the
//! smallest f are expanded, in batches, before the next f is touched; because the estimate is
//! consistent, a state is then always expanded with its fewest moves, whatever the order
//! inside the group. A batch has two phases: threads make all moves from its states, then each
//! partition of the store takes in the new states that hash to it. No locks on the store.

use crate::codec::{Codec, Critters, Layouts, hash_state, mix};
use crate::estimate::NEVER;
use crate::level::Dir;
use crate::memory::MemoryGuard;
use crate::near::Near;
use crate::physics::{Outcome, Room, Rules, State};
use crate::solution::Move;
use rayon::prelude::*;
use std::time::{Duration, Instant};

const PARTITION_BITS: u32 = 6;
const PARTITIONS: usize = 1 << PARTITION_BITS;
const LOCAL_BITS: u32 = 32 - PARTITION_BITS;
const CHUNK_BITS: u32 = 12;
const ROOT: u32 = u32::MAX;
/// Set in the `moves` of a record when the state was expanded.
const CLOSED: u16 = 1 << 15;
/// No search looks for longer solutions than this.
pub const MOST_MOVES: u32 = 8000;
const BATCH: usize = 1 << 17;

/// What a search looks for.
pub trait Aim: Sync {
    /// What the items of this state mean for the estimate. Kept for each layout.
    fn tag(&self, s: &State) -> u32;
    /// A lower bound on the moves still needed, `NEVER` for states not worth keeping. With
    /// tag 0 it may be lower than with the tag of the state's layout.
    fn estimate(&self, s: &State, tag: u32) -> u32;
    /// How far from the end the state looks. Weighted searches go by this, so it may be too
    /// high, given the estimate.
    fn guide(&self, _: &State, estimate: u32) -> u32 {
        estimate
    }
    /// Is the room solved by this state? Asked when the rules say `Solved`.
    fn accepts_end(&self, s: &State) -> bool;
    /// With `rejoins`: states with the critters in these places are asked about.
    fn meeting(&self) -> Option<&State> {
        None
    }
    /// Is this state, with the critters where `meeting` has them, as good as the target?
    fn rejoins(&self, _: &State) -> bool {
        false
    }
    /// A state at rest that is the target by itself (its estimate must be 0).
    fn target(&self) -> Option<&State> {
        None
    }
}

pub struct Options<'a> {
    pub guard: Option<&'a MemoryGuard>,
    /// Look only for solutions of at most this many moves.
    pub max_moves: u32,
    pub max_states: usize,
    pub time: Option<Duration>,
    /// With 4, A* finds a shortest solution. Above that, states are taken by their guide times
    /// this many quarters: quicker, but not shortest.
    pub weight: u32,
    /// Use all threads of the pool; small searches are quicker on one thread.
    pub parallel: bool,
    /// Keep only states whose items lie almost as on a known path.
    pub near: Option<&'a Near>,
    /// A layout that must not occur.
    pub avoid: Option<&'a [u8]>,
    /// Which critters may be moved.
    pub critters: u8,
    /// Not 0: try the moves in an order of its own, to get another one of equal solutions.
    pub seed: u64,
    /// Called now and then with the progress.
    pub progress: Option<&'a (dyn Fn(&Progress) + Sync)>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            guard: None,
            max_moves: MOST_MOVES,
            max_states: usize::MAX,
            time: None,
            weight: 4,
            parallel: true,
            near: None,
            avoid: None,
            critters: u8::MAX,
            seed: 0,
            progress: None,
        }
    }
}

impl Options<'_> {
    /// Is a solution found with these options a shortest one, and the bound a bound?
    pub fn exact(&self) -> bool {
        self.weight == 4
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Progress {
    pub f: u32,
    pub expanded: u64,
    pub states: u64,
    pub layouts: u64,
    pub bytes: u64,
    pub seconds: f64,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum End {
    Found(Vec<Move>),
    /// There is no solution within `max_moves`.
    Exhausted,
    /// Memory, states or time ran out.
    Stopped(&'static str),
}

pub struct Report {
    pub end: End,
    /// No solution has fewer moves than this (only with weight 4).
    pub bound: u32,
    pub progress: Progress,
    /// How many times more states each further move of f costs, measured near the end of an exact
    /// search; 0 when the search was too short to tell, or not exact.
    pub growth: f64,
}

/// The growth per move of f from marks (f, expanded when f was first reached), in rising f: from
/// the last mark back to the nearest one that is at least four moves back and has at most an eighth
/// of its count. The first game's solver gives up when the mark with an eighth is nearer; then a
/// search that more than doubles with every move would never get a number.
pub fn growth(marks: &[(u32, u64)]) -> f64 {
    let Some(&(last_f, last)) = marks.last() else {
        return 0.0;
    };
    for &(f, e) in marks.iter().rev() {
        if e > 0 && e * 8 <= last && last_f - f >= 4 {
            return (last as f64 / e as f64).powf(1.0 / (last_f - f) as f64);
        }
    }
    0.0
}

/// States a hash table of `slots` takes before it doubles: 4/5 of them, or 15/16 when it is
/// `crowded`, because there is no memory for a bigger one. Lookups get slower, but nothing is lost.
fn most_states(slots: usize, crowded: bool) -> usize {
    if crowded {
        slots / 16 * 15
    } else {
        slots * 4 / 5
    }
}

/// States a batch may add to one partition.
fn batch_share(batch_size: usize) -> usize {
    batch_size / PARTITIONS * 4
}

/// Bytes that must be free for the hash tables to double, from (states, slots) of each partition
/// and the bytes of a state; 0 while the next batch fills none of them to 4/5.
///
/// Each partition doubles its table on its own and drops the old one first, so it adds the size it
/// has. They fill alike: when one is due, so are all of its size, and doubling only some of them
/// would take the memory from the states for nothing. Those that have doubled already do not count:
/// counting them stopped Pearls of Wisdom (48) for want of 4 GB when 32 MB were needed.
///
/// Doubling pays only if it leaves room for more states than the old tables take when crowded, so
/// the bytes of those states are added.
pub fn table_growth(
    partitions: impl Iterator<Item = (usize, usize)> + Clone,
    batch_size: usize,
    record: usize,
) -> usize {
    let due =
        |&(len, slots): &(usize, usize)| len + batch_share(batch_size) >= most_states(slots, false);
    let Some(size) = partitions.clone().filter(due).map(|p| p.1).max() else {
        return 0;
    };
    partitions
        .filter(|p| p.1 <= size)
        .map(|(len, slots)| slots * 4 + most_states(slots, true).saturating_sub(len) * record)
        .sum()
}

#[derive(Clone, Copy)]
struct Child {
    critters: Critters,
    hash: u64,
    layout: u32,
    parent: u32,
    moves: u16,
    /// Group in which to expand it.
    f: u32,
}

#[derive(Clone, Copy)]
struct Open {
    critters: Critters,
    layout: u32,
    id: u32,
    moves: u16,
}

/// A part of the store with its own hash table and queues.
struct Partition {
    number: u32,
    /// layout u32, parent u32, moves u16 (top bit: expanded), critters.
    chunks: Vec<Box<[u8]>>,
    record: usize,
    len: usize,
    /// Open addressing: 0 = empty, else local index + 1.
    slots: Vec<u32>,
    /// No memory to double the table: fill it further, see `most_states`.
    crowded: bool,
    /// f -> states to expand.
    queues: Vec<Vec<u32>>,
    /// Smallest f put into a queue since the search last looked.
    lowest: usize,
    opened: Vec<Open>,
}

impl Partition {
    fn new(number: u32, critter_bytes: usize) -> Partition {
        Partition {
            number,
            chunks: Vec::new(),
            record: 10 + critter_bytes,
            len: 0,
            slots: vec![0; 64],
            crowded: false,
            queues: Vec::new(),
            lowest: usize::MAX,
            opened: Vec::new(),
        }
    }

    fn at(&self, i: usize) -> &[u8] {
        let k = (i & ((1 << CHUNK_BITS) - 1)) * self.record;
        &self.chunks[i >> CHUNK_BITS][k..k + self.record]
    }

    fn at_mut(&mut self, i: usize) -> &mut [u8] {
        let k = (i & ((1 << CHUNK_BITS) - 1)) * self.record;
        &mut self.chunks[i >> CHUNK_BITS][k..k + self.record]
    }

    fn key(r: &[u8]) -> (u32, Critters) {
        let mut c = [0u8; 16];
        c[..r.len() - 10].copy_from_slice(&r[10..]);
        (
            u32::from_le_bytes(r[..4].try_into().unwrap()),
            Critters::from_le_bytes(c),
        )
    }

    fn parent(r: &[u8]) -> u32 {
        u32::from_le_bytes(r[4..8].try_into().unwrap())
    }

    fn moves(r: &[u8]) -> u16 {
        u16::from_le_bytes(r[8..10].try_into().unwrap())
    }

    fn slot(hash: u64) -> usize {
        (hash >> PARTITION_BITS) as usize
    }

    fn enqueue(&mut self, f: usize, local: usize) {
        if self.queues.len() <= f {
            self.queues.resize_with(f + 1, Vec::new);
        }
        self.queues[f].push(local as u32);
        self.lowest = self.lowest.min(f);
    }

    /// Takes in a state unless it is known with as few moves.
    fn add(&mut self, c: &Child, f: usize) {
        if self.len >= most_states(self.slots.len(), self.crowded) {
            self.grow();
        }
        let mask = self.slots.len() - 1;
        let mut s = Self::slot(c.hash) & mask;
        while self.slots[s] != 0 {
            let i = self.slots[s] as usize - 1;
            let r = self.at_mut(i);
            if Self::key(r) == (c.layout, c.critters) {
                if c.moves < Self::moves(r) & !CLOSED {
                    r[4..8].copy_from_slice(&c.parent.to_le_bytes());
                    r[8..10].copy_from_slice(&c.moves.to_le_bytes());
                    self.enqueue(f, i);
                }
                return;
            }
            s = (s + 1) & mask;
        }
        let i = self.len;
        assert!(i + 1 < 1 << LOCAL_BITS, "too many states");
        if i & ((1 << CHUNK_BITS) - 1) == 0 {
            self.chunks.push(vec![0; self.record << CHUNK_BITS].into());
        }
        self.slots[s] = i as u32 + 1;
        self.len += 1;
        let r = self.at_mut(i);
        r[..4].copy_from_slice(&c.layout.to_le_bytes());
        r[4..8].copy_from_slice(&c.parent.to_le_bytes());
        r[8..10].copy_from_slice(&c.moves.to_le_bytes());
        let n = r.len() - 10;
        r[10..].copy_from_slice(&c.critters.to_le_bytes()[..n]);
        self.enqueue(f, i);
    }

    fn grow(&mut self) {
        let size = self.slots.len() * 2;
        self.slots = Vec::new();
        let mut slots = vec![0u32; size];
        for i in 0..self.len {
            let (layout, critters) = Self::key(self.at(i));
            let mut s = Self::slot(hash_state(layout, critters)) & (size - 1);
            while slots[s] != 0 {
                s = (s + 1) & (size - 1);
            }
            slots[s] = i as u32 + 1;
        }
        self.slots = slots;
    }

    /// Moves up to `limit` states of group `f` to `opened`.
    fn open(&mut self, f: usize, limit: usize) {
        self.opened.clear();
        let Some(mut queue) = self.queues.get_mut(f).map(std::mem::take) else {
            return;
        };
        while self.opened.len() < limit
            && let Some(local) = queue.pop()
        {
            if let Some(&next) = queue.len().checked_sub(8).and_then(|k| queue.get(k)) {
                prefetch(self.at(next as usize).as_ptr());
            }
            let r = self.at_mut(local as usize);
            let moves = Self::moves(r);
            if moves & CLOSED != 0 {
                continue;
            }
            r[8..10].copy_from_slice(&(moves | CLOSED).to_le_bytes());
            let (layout, critters) = Self::key(r);
            let id = local << PARTITION_BITS | self.number;
            self.opened.push(Open {
                critters,
                layout,
                id,
                moves,
            });
        }
        self.queues[f] = queue;
    }

    fn bytes(&self) -> usize {
        let queues: usize = self.queues.iter().map(|q| q.capacity() * 4).sum();
        (self.chunks.len() * self.record << CHUNK_BITS) + self.slots.len() * 4 + queues
    }
}

/// What all tasks of a batch share.
struct Job<'a> {
    layouts: &'a Layouts,
    target: Option<(u32, Critters)>,
    meeting: Option<Critters>,
    limit: u32,
    options: &'a Options<'a>,
}

struct Found {
    moves: u32,
    parent: u32,
    /// The state reached, or None if the last move solved the room.
    state: Option<(u32, Critters)>,
}

/// One slice of a batch with everything a thread needs to expand it.
struct Task<'a> {
    room: Room<'a>,
    state: State,
    layout: Option<u32>,
    tag: u32,
    /// Distance of this layout from the known path.
    near: u8,
    bytes: Vec<u8>,
    plain: Vec<u8>,
    out: Vec<Vec<Child>>,
    found: Option<Found>,
}

pub struct Search<'a> {
    rules: &'a Rules,
    codec: &'a Codec<'a>,
    aim: &'a dyn Aim,
}

impl<'a> Search<'a> {
    pub fn new(rules: &'a Rules, codec: &'a Codec<'a>, aim: &'a dyn Aim) -> Search<'a> {
        Search { rules, codec, aim }
    }

    pub fn run(&self, start: &State, options: &Options) -> Report {
        assert!(options.max_moves <= MOST_MOVES);
        let began = Instant::now();
        let layouts = Layouts::new(self.codec.layout_bytes);
        let critter_bytes = self.codec.critter_bits.div_ceil(8) as usize;
        let mut store: Vec<Partition> = (0..PARTITIONS as u32)
            .map(|p| Partition::new(p, critter_bytes))
            .collect();
        let parallel = options.parallel && rayon::current_num_threads() > 1;
        let threads = rayon::current_num_threads();
        let batch_size = (options.max_states / 8).clamp(1 << 12, BATCH);
        let mut tasks: Vec<Task> = (0..if parallel { threads * 4 } else { 1 })
            .map(|_| Task {
                room: Room::new(self.rules),
                state: self.rules.start.clone(),
                layout: None,
                tag: 0,
                near: 0,
                bytes: Vec::new(),
                plain: Vec::new(),
                out: (0..PARTITIONS).map(|_| Vec::new()).collect(),
                found: None,
            })
            .collect();

        let mut progress = Progress::default();
        let mut marks: Vec<(u32, u64)> = Vec::new();
        let mut best: Option<Found> = None;
        let mut bytes = Vec::new();
        self.codec.layout(start, &mut bytes);
        let (layout, tag) = layouts.intern(&bytes, || self.aim.tag(start));
        let critters = self.codec.critters(start);
        let target = self.aim.target().map(|s| {
            self.codec.layout(s, &mut bytes);
            let layout = layouts.intern(&bytes, || self.aim.tag(s)).0;
            (layout, self.codec.critters(s))
        });
        let meeting = self.aim.meeting().map(|s| self.codec.critters(s));
        let estimate = self.aim.estimate(start, tag);
        let mut f = estimate as usize;
        if estimate != NEVER && estimate <= options.max_moves {
            let hash = hash_state(layout, critters);
            f = self.group(start, 0, estimate, options) as usize;
            let root = Child {
                critters,
                hash,
                layout,
                parent: ROOT,
                moves: 0,
                f: f as u32,
            };
            store[hash as usize % PARTITIONS].add(&root, f);
        }
        let mut batch: Vec<Open> = Vec::new();
        let mut last_report = Instant::now();
        let end = loop {
            // With the plain estimate f never goes down; a weighted one gives no such promise.
            for p in &mut store {
                f = f.min(std::mem::replace(&mut p.lowest, usize::MAX));
            }
            let top = store.iter().map(|p| p.queues.len()).max().unwrap();
            while f < top
                && store
                    .iter()
                    .all(|p| p.queues.get(f).is_none_or(|q| q.is_empty()))
            {
                for p in &mut store {
                    if let Some(q) = p.queues.get_mut(f) {
                        *q = Vec::new();
                    }
                }
                f += 1;
            }
            if let Some(b) = &best
                && (f >= top || b.moves as usize <= f || !options.exact())
            {
                break None;
            }
            if f >= top {
                break Some(End::Exhausted);
            }
            let states: usize = store.iter().map(|p| p.len).sum();
            if marks.last().is_none_or(|m| m.0 < f as u32) {
                marks.push((f as u32, progress.expanded));
            }
            progress.f = f as u32;
            progress.states = states as u64;
            progress.seconds = began.elapsed().as_secs_f64();
            if states >= options.max_states {
                break Some(End::Stopped("states"));
            }
            if options.time.is_some_and(|t| began.elapsed() >= t) {
                break Some(End::Stopped("time"));
            }
            if let Some(g) = options.guard {
                if let Some(why) = g.should_stop() {
                    break Some(End::Stopped(why));
                }
                let tables: usize = store.iter().map(|p| p.slots.len() * 4).sum();
                let sizes = store.iter().map(|p| (p.len, p.slots.len()));
                let extra = table_growth(sizes, batch_size, store[0].record);
                let crowded = extra > 0 && tables > 1 << 24 && !g.can_grow(extra as i64);
                let full = |p: &Partition| {
                    p.len + batch_share(batch_size) >= most_states(p.slots.len(), true)
                };
                if crowded && store.iter().any(full) {
                    break Some(End::Stopped("memory"));
                }
                for p in &mut store {
                    p.crowded = crowded;
                }
            }
            if let Some(report) = options.progress
                && last_report.elapsed() >= Duration::from_secs(1)
            {
                last_report = Instant::now();
                progress.layouts = layouts.len() as u64;
                progress.bytes =
                    (store.iter().map(|p| p.bytes()).sum::<usize>() + layouts.memory()) as u64;
                report(&progress);
            }

            for_each(parallel, &mut store, |_, p| {
                p.open(f, batch_size / PARTITIONS)
            });
            batch.clear();
            for p in &store {
                batch.extend_from_slice(&p.opened);
            }
            // States with the same layout follow each other.
            if parallel {
                batch.par_sort_unstable_by_key(|o| (o.layout, o.id));
            } else {
                batch.sort_unstable_by_key(|o| (o.layout, o.id));
            }
            progress.expanded += batch.len() as u64;
            let slice = batch.len().div_ceil(tasks.len()).max(1);
            let limit = match &best {
                Some(b) => b.moves - 1,
                None => options.max_moves,
            };
            for_each(parallel, &mut tasks, |i, t| {
                let from = (i * slice).min(batch.len());
                let to = (from + slice).min(batch.len());
                let batch = &batch[from..to];
                let job = Job {
                    layouts: &layouts,
                    target,
                    meeting,
                    limit,
                    options,
                };
                self.expand(t, batch, &job);
            });
            for t in &mut tasks {
                if let Some(found) = t.found.take()
                    && best.as_ref().is_none_or(|b| found.moves < b.moves)
                {
                    best = Some(found);
                }
            }
            let tasks = &tasks;
            for_each(parallel, &mut store, |i, p| {
                for t in tasks {
                    let list = &t.out[i];
                    for (k, c) in list.iter().enumerate() {
                        if let Some(next) = list.get(k + 12) {
                            let s = Partition::slot(next.hash) & (p.slots.len() - 1);
                            prefetch(&p.slots[s]);
                        }
                        if let Some(next) = list.get(k + 5) {
                            let s = p.slots[Partition::slot(next.hash) & (p.slots.len() - 1)];
                            if s != 0 {
                                prefetch(p.at(s as usize - 1).as_ptr());
                            }
                        }
                        p.add(c, c.f as usize);
                    }
                }
            });
        };
        progress.states = store.iter().map(|p| p.len as u64).sum();
        progress.layouts = layouts.len() as u64;
        progress.bytes = (store.iter().map(|p| p.bytes()).sum::<usize>() + layouts.memory()) as u64;
        progress.seconds = began.elapsed().as_secs_f64();
        let growth = if options.exact() { growth(&marks) } else { 0.0 };
        match end {
            Some(end) => {
                let bound = if end == End::Exhausted {
                    options.max_moves + 1
                } else {
                    f as u32
                };
                Report {
                    end,
                    bound,
                    progress,
                    growth,
                }
            }
            None => {
                let best = best.unwrap();
                let moves = self.path(&store, &layouts, start, &best);
                Report {
                    end: End::Found(moves),
                    bound: (f as u32).min(best.moves),
                    progress,
                    growth,
                }
            }
        }
    }

    fn group(&self, s: &State, moves: u32, estimate: u32, options: &Options) -> u32 {
        if options.weight == 4 {
            moves + estimate
        } else {
            moves + self.aim.guide(s, estimate) * options.weight / 4
        }
    }

    fn expand(&self, t: &mut Task<'a>, batch: &[Open], job: &Job) {
        t.out.iter_mut().for_each(Vec::clear);
        let options = job.options;
        let mut steps: Vec<(usize, Dir)> = (0..self.rules.critters)
            .filter(|c| options.critters >> c & 1 != 0)
            .flat_map(|c| Dir::ALL.map(|d| (c, d)))
            .collect();
        if options.seed != 0 {
            steps.sort_by_key(|&(c, d)| mix(options.seed ^ (c * 4 + d as usize) as u64));
        }
        for o in batch {
            self.load(t, o, job);
            let moves = (o.moves & !CLOSED) as u32;
            for &(c, d) in &steps {
                let outcome = t.room.step(c, d);
                self.take(t, o, outcome, moves + 1, job);
                if outcome != Outcome::Blocked {
                    t.room.undo();
                }
            }
        }
    }

    /// Makes `o` the state of the task's room.
    fn load(&self, t: &mut Task<'a>, o: &Open, job: &Job) {
        if t.layout == Some(o.layout) {
            self.codec.place_critters(o.critters, &mut t.state);
            let n = self.rules.critters;
            let placed = t.state.placed & ((1 << n) - 1);
            t.room
                .load_critters(&t.state.pos[..n], &t.state.stick[..n], placed);
        } else {
            t.tag = job.layouts.get(o.layout, &mut t.bytes);
            self.codec.place_layout(&t.bytes, &mut t.state);
            self.codec.place_critters(o.critters, &mut t.state);
            t.room.load(&t.state);
            t.layout = Some(o.layout);
            if let Some(near) = job.options.near {
                t.near = near.of(&t.bytes, &mut t.plain);
            }
        }
    }

    /// Takes the state the room is in now as a child of `o`, if it is worth it.
    #[inline(always)]
    fn take(&self, t: &mut Task<'a>, o: &Open, outcome: Outcome, moves: u32, job: &Job) {
        let better = |t: &Task| t.found.as_ref().is_none_or(|f| moves < f.moves);
        let parent = o.id;
        if outcome == Outcome::Solved {
            if moves <= job.limit && self.aim.accepts_end(&t.room.state) && better(t) {
                t.found = Some(Found {
                    moves,
                    parent,
                    state: None,
                });
            }
            return;
        }
        if outcome != Outcome::Rest {
            return;
        }
        let items = !((1u64 << self.rules.critters) - 1);
        let same = t.room.changed() & items == 0 && t.room.state.stars == t.room.base().stars;
        let fits = |e: u32| e != NEVER && moves + e <= job.limit;
        let mut estimate = self
            .aim
            .estimate(&t.room.state, if same { t.tag } else { 0 });
        if !fits(estimate) {
            return;
        }
        let mut layout = o.layout;
        if !same {
            self.codec.layout(&t.room.state, &mut t.bytes);
            if job.options.avoid == Some(&t.bytes) {
                return;
            }
            if let Some(near) = job.options.near
                && !near.admit(&t.bytes, t.near, &mut t.plain)
            {
                return;
            }
            let tag;
            (layout, tag) = (job.layouts).intern(&t.bytes, || self.aim.tag(&t.room.state));
            if tag != 0 {
                estimate = self.aim.estimate(&t.room.state, tag);
                if !fits(estimate) {
                    return;
                }
            }
        }
        let critters = self.codec.critters(&t.room.state);
        if job.target == Some((layout, critters))
            || job.meeting == Some(critters) && self.aim.rejoins(&t.room.state)
        {
            if better(t) {
                t.found = Some(Found {
                    moves,
                    parent,
                    state: Some((layout, critters)),
                });
            }
            return;
        }
        let hash = hash_state(layout, critters);
        t.out[hash as usize % PARTITIONS].push(Child {
            critters,
            hash,
            layout,
            parent,
            moves: moves as u16,
            f: self.group(&t.room.state, moves, estimate, job.options),
        });
    }

    /// The moves from `start` to the state found. Equal movers may have been swapped in the
    /// keys, so every step is found again by trying all moves.
    fn path(
        &self,
        store: &[Partition],
        layouts: &Layouts,
        start: &State,
        end: &Found,
    ) -> Vec<Move> {
        let mut keys = Vec::new();
        let mut id = end.parent;
        while id != ROOT {
            let p = &store[(id & (PARTITIONS as u32 - 1)) as usize];
            let r = p.at((id >> PARTITION_BITS) as usize);
            keys.push(Partition::key(r));
            id = Partition::parent(r);
        }
        keys.pop();
        let mut room = Room::new(self.rules);
        room.load(start);
        let mut out = Vec::new();
        let (mut bytes, mut want) = (Vec::new(), Vec::new());
        for (layout, critters) in keys.into_iter().rev() {
            layouts.get(layout, &mut want);
            // Only states at rest have keys: after a fatal move an item may still be counted
            // in the room although it is outside.
            let step = self.find_step(&mut room, |room, outcome| {
                outcome == Outcome::Rest && self.codec.critters(&room.state) == critters && {
                    self.codec.layout(&room.state, &mut bytes);
                    bytes == want
                }
            });
            room.commit();
            out.push(step);
        }
        // The last step solves the room, or gets it where it should be.
        if let Some((layout, _)) = end.state {
            layouts.get(layout, &mut want);
        }
        let step = self.find_step(&mut room, |room, outcome| match end.state {
            None => outcome == Outcome::Solved && self.aim.accepts_end(&room.state),
            Some((_, critters)) => {
                outcome == Outcome::Rest && self.codec.critters(&room.state) == critters && {
                    self.codec.layout(&room.state, &mut bytes);
                    bytes == want
                }
            }
        });
        out.push(step);
        out
    }

    /// The step from here with a good result. The room is left in that state.
    fn find_step(&self, room: &mut Room, mut good: impl FnMut(&Room, Outcome) -> bool) -> Move {
        for c in 0..self.rules.critters {
            for d in Dir::ALL {
                let outcome = room.step(c, d);
                if outcome == Outcome::Blocked {
                    continue;
                }
                if good(room, outcome) {
                    return (c as u8, d);
                }
                room.undo();
            }
        }
        panic!(
            "{}: a step of the solution cannot be repeated",
            self.rules.level.name
        )
    }
}

fn for_each<T: Send>(parallel: bool, items: &mut [T], f: impl Fn(usize, &mut T) + Sync) {
    if parallel {
        items.par_iter_mut().enumerate().for_each(|(i, t)| f(i, t));
    } else {
        items.iter_mut().enumerate().for_each(|(i, t)| f(i, t));
    }
}

/// Tells the processor that the memory at `p` will be needed soon.
#[inline(always)]
fn prefetch<T>(p: *const T) {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: a hint; it cannot fault and changes nothing but timing.
    unsafe {
        std::arch::asm!("prfm pldl1keep, [{0}]", in(reg) p, options(nostack, preserves_flags, readonly));
    }
    #[cfg(target_arch = "x86_64")]
    // SAFETY: as above.
    unsafe {
        std::arch::x86_64::_mm_prefetch(p as *const i8, std::arch::x86_64::_MM_HINT_T0);
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let _ = p;
}

/// Getting the room into one exact state.
pub struct Reach<'a> {
    pub estimate: &'a crate::estimate::Estimate<'a>,
    pub to: &'a State,
}

impl Aim for Reach<'_> {
    fn tag(&self, s: &State) -> u32 {
        self.estimate.tag(s)
    }

    fn estimate(&self, s: &State, tag: u32) -> u32 {
        self.estimate.of(s, tag)
    }

    fn guide(&self, s: &State, estimate: u32) -> u32 {
        self.estimate.sum(s).max(estimate)
    }

    fn accepts_end(&self, _: &State) -> bool {
        false
    }

    fn target(&self) -> Option<&State> {
        Some(self.to)
    }
}

/// Getting the critters to given places so that the known moves from there on still work.
pub struct Rejoin<'a> {
    pub estimate: &'a crate::estimate::Estimate<'a>,
    pub to: &'a State,
    /// Do the remaining moves solve the room from this state?
    pub works: &'a (dyn Fn(&State) -> bool + Sync),
}

impl Aim for Rejoin<'_> {
    fn tag(&self, _: &State) -> u32 {
        0
    }

    fn estimate(&self, s: &State, tag: u32) -> u32 {
        self.estimate.of(s, tag)
    }

    fn accepts_end(&self, _: &State) -> bool {
        false
    }

    fn meeting(&self) -> Option<&State> {
        Some(self.to)
    }

    fn rejoins(&self, s: &State) -> bool {
        (self.works)(s)
    }
}

/// The goal of a whole room, with all stars or with any number of them.
pub struct Finish<'a> {
    pub estimate: &'a crate::estimate::Estimate<'a>,
    pub all_stars: bool,
}

impl Aim for Finish<'_> {
    fn tag(&self, s: &State) -> u32 {
        self.estimate.tag(s)
    }

    fn estimate(&self, s: &State, tag: u32) -> u32 {
        self.estimate.of(s, tag)
    }

    fn accepts_end(&self, s: &State) -> bool {
        !self.all_stars || s.stars == 0
    }
}
