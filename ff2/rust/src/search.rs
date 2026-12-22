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
const LOCAL: u32 = (1 << LOCAL_BITS) - 1;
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

/// A state on its way to its partition. There are more of these than of new states, so they are
/// kept to 32 bytes.
#[derive(Clone, Copy)]
struct Child {
    /// The lower and the upper half.
    critters: [u64; 2],
    layout: u32,
    parent: u32,
    /// See `Partition::slot`.
    slot: u32,
    moves: u16,
    /// Group in which to expand it.
    f: u16,
}

impl Child {
    fn critters(&self) -> Critters {
        (self.critters[1] as Critters) << 64 | self.critters[0] as Critters
    }
}

/// The head of a record: layout u32, parent u32, moves u16 (top bit: expanded).
const HEAD: usize = 10;
/// A record with the longest key. Records are read and written in this size, which is quicker
/// than in their own, so the chunks have some bytes to spare at the end.
const LONGEST: usize = HEAD + 16;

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
    /// Records: the head, then as many bytes of the critters as they need.
    chunks: Vec<Box<[u8]>>,
    record: usize,
    /// The bits of the critters that belong to a record.
    mask: Critters,
    len: usize,
    /// Open addressing: 0 = empty, else local index + 1, and above it the upper bits of
    /// `Child::slot`. So hardly any record of another state has to be fetched.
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
            record: HEAD + critter_bytes,
            mask: Critters::MAX
                .checked_shr(128 - 8 * critter_bytes as u32)
                .unwrap_or(0),
            len: 0,
            slots: vec![0; 64],
            crowded: false,
            queues: Vec::new(),
            lowest: usize::MAX,
            opened: Vec::new(),
        }
    }

    /// Record number `i`, and what follows it.
    #[inline(always)]
    fn at(&self, i: usize) -> &[u8; LONGEST] {
        let k = (i & ((1 << CHUNK_BITS) - 1)) * self.record;
        self.chunks[i >> CHUNK_BITS][k..k + LONGEST]
            .try_into()
            .unwrap()
    }

    #[inline(always)]
    fn at_mut(&mut self, i: usize) -> &mut [u8; LONGEST] {
        let k = (i & ((1 << CHUNK_BITS) - 1)) * self.record;
        (&mut self.chunks[i >> CHUNK_BITS][k..k + LONGEST])
            .try_into()
            .unwrap()
    }

    #[inline(always)]
    fn key(&self, r: &[u8; LONGEST]) -> (u32, Critters) {
        (
            u32::from_le_bytes(r[..4].try_into().unwrap()),
            Critters::from_le_bytes(r[HEAD..].try_into().unwrap()) & self.mask,
        )
    }

    fn parent(r: &[u8; LONGEST]) -> u32 {
        u32::from_le_bytes(r[4..8].try_into().unwrap())
    }

    fn moves(r: &[u8; LONGEST]) -> u16 {
        u16::from_le_bytes(r[8..10].try_into().unwrap())
    }

    /// Where to look for a state in the table, as far as a table can ever need it: a partition
    /// has less than 2^LOCAL_BITS states.
    fn slot(hash: u64) -> u32 {
        (hash >> PARTITION_BITS) as u32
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
        let mut s = c.slot as usize & mask;
        let key = (c.layout, c.critters());
        while self.slots[s] != 0 {
            let v = self.slots[s];
            let i = (v & LOCAL) as usize - 1;
            if (v ^ c.slot) & !LOCAL == 0 && self.key(self.at(i)) == key {
                let r = self.at_mut(i);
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
            let bytes = (self.record << CHUNK_BITS) + LONGEST - self.record;
            self.chunks.push(vec![0; bytes].into());
        }
        self.slots[s] = c.slot & !LOCAL | (i as u32 + 1);
        self.len += 1;
        let r = self.at_mut(i);
        r[..4].copy_from_slice(&c.layout.to_le_bytes());
        r[4..8].copy_from_slice(&c.parent.to_le_bytes());
        r[8..10].copy_from_slice(&c.moves.to_le_bytes());
        // What goes beyond the record belongs to the next ones, which are still to be written.
        r[HEAD..].copy_from_slice(&key.1.to_le_bytes());
        self.enqueue(f, i);
    }

    fn grow(&mut self) {
        let size = self.slots.len() * 2;
        self.slots = Vec::new();
        let mut slots = vec![0u32; size];
        for i in 0..self.len {
            let (layout, critters) = self.key(self.at(i));
            let slot = Self::slot(hash_state(layout, critters));
            let mut s = slot as usize & (size - 1);
            while slots[s] != 0 {
                s = (s + 1) & (size - 1);
            }
            slots[s] = slot & !LOCAL | (i as u32 + 1);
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
            let (layout, critters) = self.key(self.at(local as usize));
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
        ((self.chunks.len() * self.record) << CHUNK_BITS) + self.slots.len() * 4 + queues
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
        let mut tasks: Vec<Task> = (0..if parallel { threads * 8 } else { 1 })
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
                critters: [critters as u64, (critters >> 64) as u64],
                layout,
                parent: ROOT,
                slot: Partition::slot(hash),
                moves: 0,
                f: f as u16,
            };
            store[hash as usize % PARTITIONS].add(&root, f);
        }
        let mut batch: Vec<Open> = Vec::new();
        // The layout of each state of the batch and its number there, sorted. That is quicker
        // than sorting the states.
        let mut order: Vec<u64> = Vec::new();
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
            order.clear();
            order.extend((batch.iter().zip(0..)).map(|(o, k)| (o.layout as u64) << 32 | k));
            if parallel {
                order.par_sort_unstable();
            } else {
                order.sort_unstable();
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
                let states = order[from..to].iter().map(|&k| &batch[k as u32 as usize]);
                let job = Job {
                    layouts: &layouts,
                    target,
                    meeting,
                    limit,
                    options,
                };
                self.expand(t, states, &job);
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
                            let s = next.slot as usize & (p.slots.len() - 1);
                            prefetch(&p.slots[s]);
                        }
                        if let Some(next) = list.get(k + 5) {
                            let s = p.slots[next.slot as usize & (p.slots.len() - 1)];
                            if s != 0 && (s ^ next.slot) & !LOCAL == 0 {
                                prefetch(p.at((s & LOCAL) as usize - 1).as_ptr());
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
                    end: moves.map_or(End::Stopped(LOST_WAY), End::Found),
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

    fn expand<'b>(&self, t: &mut Task<'a>, states: impl Iterator<Item = &'b Open>, job: &Job) {
        t.out.iter_mut().for_each(Vec::clear);
        let options = job.options;
        let mut steps: Vec<(usize, Dir)> = (0..self.rules.critters)
            .filter(|c| options.critters >> c & 1 != 0)
            .flat_map(|c| Dir::ALL.map(|d| (c, d)))
            .collect();
        if options.seed != 0 {
            steps.sort_by_key(|&(c, d)| mix(options.seed ^ (c * 4 + d as usize) as u64));
        }
        for o in states {
            self.load(t, o, job);
            let moves = (o.moves & !CLOSED) as u32;
            for &(c, d) in &steps {
                let mut tried = Some(t.room.step(c, d));
                while let Some(outcome) = tried {
                    self.take(t, o, outcome, moves + 1, job);
                    if outcome != Outcome::Blocked {
                        t.room.undo();
                    }
                    tried = t.room.turned(c, d);
                }
            }
        }
    }

    /// Makes `o` the state of the task's room.
    fn load(&self, t: &mut Task<'a>, o: &Open, job: &Job) {
        if t.layout == Some(o.layout) && t.state.odd.is_empty() {
            self.codec.place_critters(o.critters, &mut t.state);
            t.room.load_critters(&t.state);
        } else {
            t.tag = job.layouts.get(o.layout, &mut t.bytes);
            self.codec.place_layout(&t.bytes, &mut t.state);
            self.codec.place_critters(o.critters, &mut t.state);
            self.codec.place_odd(&t.bytes, &mut t.state);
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
        let plain = t.room.is_plain();
        if !plain && !self.codec.holds(&t.room.state) {
            return;
        }
        let same =
            plain && t.room.changed() & items == 0 && t.room.state.stars == t.room.base().stars;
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
            critters: [critters as u64, (critters >> 64) as u64],
            layout,
            parent,
            slot: Partition::slot(hash),
            moves: moves as u16,
            // An exact search never gets that far, for another one it is all the same.
            f: self
                .group(&t.room.state, moves, estimate, job.options)
                .min(u16::MAX as u32) as u16,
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
    ) -> Option<Vec<Move>> {
        let mut keys = Vec::new();
        let mut id = end.parent;
        while id != ROOT {
            let p = &store[(id & (PARTITIONS as u32 - 1)) as usize];
            let r = p.at((id >> PARTITION_BITS) as usize);
            keys.push(p.key(r));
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
            let step = find_step(self.codec, &mut room, |room, outcome| {
                let s = &room.state;
                outcome == Outcome::Rest && self.codec.is_key(s, &want, critters, &mut bytes)
            })?;
            room.commit();
            out.push(step);
        }
        // The last step solves the room, or gets it where it should be.
        if let Some((layout, _)) = end.state {
            layouts.get(layout, &mut want);
        }
        let step = find_step(self.codec, &mut room, |room, outcome| match end.state {
            None => outcome == Outcome::Solved && self.aim.accepts_end(&room.state),
            Some((_, critters)) => {
                let s = &room.state;
                outcome == Outcome::Rest && self.codec.is_key(s, &want, critters, &mut bytes)
            }
        })?;
        out.push(step);
        Some(out)
    }
}

/// Why a search ends without the solution it knows of. The keys do not tell equal movers apart,
/// but where movers share cells it matters which one comes first in the room's list.
pub(crate) const LOST_WAY: &str = "a solution, but only with equal objects swapped";

/// The step from here with a good result. The room is left in that state. There may be none if
/// movers shared cells on the way, see `LOST_WAY`.
pub(crate) fn find_step(
    codec: &Codec,
    room: &mut Room,
    mut good: impl FnMut(&Room, Outcome) -> bool,
) -> Option<Move> {
    for c in 0..room.rules.critters {
        for d in Dir::ALL {
            let mut tried = Some(room.step(c, d));
            while let Some(outcome) = tried {
                if outcome != Outcome::Blocked {
                    if good(room, outcome) {
                        return Some((c as u8, d));
                    }
                    room.undo();
                }
                tried = room.turned(c, d);
            }
        }
    }
    assert!(
        codec.overlaps() > 0,
        "{}: a step of the solution cannot be repeated",
        room.rules.level.name
    );
    None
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
pub(crate) fn prefetch<T>(p: *const T) {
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
