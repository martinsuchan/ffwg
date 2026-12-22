//! Breadth-first search within a known length: for rooms whose A* search does not fit into
//! memory. After the first game's solver (solver/docs/050 and 053).
//!
//! The question is "is there a solution of at most `max_moves` moves?". The search goes layer by
//! layer from the start and drops every state that cannot be solved within that length, by the
//! same estimate as A*. The first solution it meets is a shortest one, and an empty layer proves
//! that there is none. With one move less than a known solution, that proves the known one
//! shortest.
//!
//! It keeps exactly the states that A* does, in a few bytes each instead of about 20:
//!
//! - a state is one integer, the number of its layout times the ways the critters can stand, plus
//!   the number of the way they do. The visited set ([`table`](crate::table)) stores only the
//!   part of it that its place does not tell. The set is exact.
//! - no state keeps its moves, parent or estimate. The moves follow from the layer.
//! - only the current and the next layer are kept as lists.
//!
//! **The moves of a solution** are found by more searches. In a *tracked* search the states also
//! carry the number of their ancestor in one middle layer, so it ends with one state halfway.
//! Searches from the start to that state and from there to the goal halve the way again, until
//! single moves are left. A search meant as a proof does without: if it finds a solution after
//! all, a tracked one within its length follows.
//!
//! All threads expand and insert at once, so the order within a layer varies from run to run. The
//! length found, every proof and the number of states in every layer do not.

use crate::codec::{Codec, Layouts};
use crate::estimate::{Estimate, Fields, NEVER};
use crate::level::Dir;
use crate::memory::MemoryGuard;
use crate::physics::{Outcome, Room, Rules, State};
use crate::search::{Aim, End, LOST_WAY, Progress, Reach, Report, find_step, growth};
use crate::solution::Move;
use crate::table::{Home, Visited};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// States per piece of a layer, the unit of work for a thread.
const PIECE: usize = 4096;
/// Inserts a thread collects, so that their memory is on its way when they run.
const BATCH: usize = 64;
/// The first table has at most this many bytes. Then it grows so many times over.
const FIRST_TABLE: u64 = 1 << 20;
const GROWTH: u64 = 4;
/// The main table grows once it is this full, if it still may.
const CROWDED: f64 = 0.8;
/// Share of the free memory for the main table. The rest is for the layers, the layouts and the
/// wide tables.
const MAIN_SHARE: f64 = 0.7;
/// Layouts the first main table is made for, and one that is made in full size at once.
const FIRST_LAYOUTS: u64 = 1 << 14;
const ALL_LAYOUTS: u64 = 1 << 24;
/// When memory runs short, a wide table may be smaller than planned, down to this.
const SMALLEST_WIDE: u64 = 64 << 20;
/// Bits of a state's number, and the layouts there have to be numbers for at least.
const NUMBER_BITS: u32 = 62;
const FEWEST_LAYOUTS: u64 = 1 << 22;
/// Bits below the number for the move a state was reached by. Rooms with so many ways for the
/// critters to stand that too few would be left for the layouts do without.
const BACK_BITS: u32 = 6;
const ENOUGH_LAYOUTS: u64 = 1 << 26;

#[derive(Clone)]
pub struct LayerOptions<'a> {
    /// Stops the search when memory runs out, and sizes the tables.
    pub guard: Option<&'a MemoryGuard>,
    /// Look for solutions of at most this many moves.
    pub max_moves: u32,
    pub max_states: u64,
    pub time: Option<Duration>,
    pub threads: usize,
    /// A solution is expected, so keep what its moves are found with: 4 more bytes for each state
    /// of the current layers, and one layer more.
    pub tracked: bool,
    /// Make a main table of this many bytes at the start and keep it. While a table grows, the
    /// old and the new one exist side by side; this is for searches that have no room for that.
    pub table: Option<u64>,
    /// First and largest size of the main table in bytes, instead of by the free memory (tests).
    pub sizes: Option<(u64, u64)>,
    /// Once the main table has its full size and is full, it forgets its oldest states for new
    /// ones. A state reached again after that is searched again, so this takes longer and the
    /// states count some twice. Outcome and length stay right.
    pub forget: bool,
    /// Called now and then with the progress; `f` is the move being made.
    pub progress: Option<&'a (dyn Fn(&Progress) + Sync)>,
}

impl Default for LayerOptions<'_> {
    fn default() -> Self {
        LayerOptions {
            guard: None,
            max_moves: 0,
            max_states: u64::MAX,
            time: None,
            threads: rayon::current_num_threads(),
            tracked: false,
            table: None,
            sizes: None,
            forget: false,
            progress: None,
        }
    }
}

pub struct LayerReport {
    /// As A* gives it. The bound of a search that was stopped is only the layers it finished.
    pub report: Report,
    /// States in every layer, from the start.
    pub layers: Vec<u64>,
}

/// A state of a layer: its number, and below it how to get back to where it was reached from.
trait Entry: Copy + Send + Sync {
    const TRACKED: bool;
    /// `tag`: the number of the state's ancestor in the middle layer, once that is passed.
    fn new(state: u64, tag: u32) -> Self;
    fn state(self) -> u64;
    fn tag(self) -> u32;
}

impl Entry for u64 {
    const TRACKED: bool = false;

    fn new(state: u64, _: u32) -> u64 {
        state
    }

    fn state(self) -> u64 {
        self
    }

    fn tag(self) -> u32 {
        0
    }
}

#[derive(Clone, Copy)]
#[repr(C, packed(4))]
struct Tagged {
    state: u64,
    tag: u32,
}

impl Entry for Tagged {
    const TRACKED: bool = true;

    fn new(state: u64, tag: u32) -> Tagged {
        Tagged { state, tag }
    }

    fn state(self) -> u64 {
        self.state
    }

    fn tag(self) -> u32 {
        self.tag
    }
}

/// Part of a layer. `gauge` counts the bytes of all pieces alive.
struct Piece<E> {
    entries: Vec<E>,
    gauge: Arc<AtomicU64>,
}

impl<E: Entry> Piece<E> {
    /// Sorted, so that states with the same layout follow each other.
    fn new(mut entries: Vec<E>, gauge: &Arc<AtomicU64>) -> Arc<Piece<E>> {
        entries.sort_unstable_by_key(|e| e.state());
        let gauge = Arc::clone(gauge);
        gauge.fetch_add((entries.capacity() * size_of::<E>()) as u64, Relaxed);
        Arc::new(Piece { entries, gauge })
    }
}

impl<E> Drop for Piece<E> {
    fn drop(&mut self) {
        let bytes = (self.entries.capacity() * size_of::<E>()) as u64;
        self.gauge.fetch_sub(bytes, Relaxed);
    }
}

type Layer<E> = Vec<Arc<Piece<E>>>;

fn states_in<E>(layer: &Layer<E>) -> u64 {
    layer.iter().map(|p| p.entries.len() as u64).sum()
}

/// The state with this tag in the middle layer.
fn tagged_state<E: Entry>(layer: &Layer<E>, tag: u32) -> u64 {
    let mut left = tag as usize;
    for p in layer {
        if let Some(e) = p.entries.get(left) {
            return e.state();
        }
        left -= p.entries.len();
    }
    panic!("no state {tag} in the middle layer")
}

/// Collects one thread's new states into pieces.
struct Sink<'a, E> {
    open: Vec<E>,
    done: Layer<E>,
    gauge: &'a Arc<AtomicU64>,
}

impl<E: Entry> Sink<'_, E> {
    #[inline]
    fn push(&mut self, entry: E) {
        if self.open.len() == self.open.capacity() {
            self.make_room();
        }
        self.open.push(entry);
    }

    /// Doubles the first piece up to its full size, so that small layers stay small.
    fn make_room(&mut self) {
        if self.open.len() >= PIECE {
            let full = std::mem::take(&mut self.open);
            self.done.push(Piece::new(full, self.gauge));
        }
        let more = if self.done.is_empty() {
            self.open.len().max(PIECE / 64)
        } else {
            PIECE
        };
        self.open.reserve_exact(more);
    }

    fn finish(mut self) -> Layer<E> {
        if !self.open.is_empty() {
            self.open.shrink_to_fit();
            self.done.push(Piece::new(self.open, self.gauge));
        }
        self.done
    }
}

/// A piece of the layer to expand, taken by the thread that does, and the tag of its first state
/// if tags refer to this layer.
struct Share<E> {
    piece: Mutex<Option<Arc<Piece<E>>>>,
    first_tag: Option<u32>,
}

/// The work that fills one layer.
struct Round<E> {
    shares: Vec<Share<E>>,
    /// The next share to take.
    next: AtomicUsize,
    /// States expanded so far.
    expanded: AtomicU64,
    /// Sends every thread home after its current piece.
    pause: AtomicBool,
    /// More layouts than there are numbers for.
    overflow: AtomicBool,
    /// The tag of a state from which a move reached the goal.
    found: Mutex<Option<u32>>,
}

impl<E: Entry> Round<E> {
    fn new(layer: Layer<E>, tagged: bool) -> Round<E> {
        let mut first = 0;
        let share = |p: Arc<Piece<E>>| {
            let first_tag = tagged.then_some(first as u32);
            first += p.entries.len();
            Share {
                piece: Mutex::new(Some(p)),
                first_tag,
            }
        };
        Round {
            shares: layer.into_iter().map(share).collect(),
            next: AtomicUsize::new(0),
            expanded: AtomicU64::new(0),
            pause: AtomicBool::new(false),
            overflow: AtomicBool::new(false),
            found: Mutex::new(None),
        }
    }

    /// Shares no thread has taken yet.
    fn left(&self) -> usize {
        self.shares.len().saturating_sub(self.next.load(Relaxed))
    }
}

/// How the search from one state to one goal ended.
enum Ended {
    /// The goal is this many moves away. A state on the way there and its distance, if the search
    /// was tracked and got past the middle layer.
    Found(u32, Option<(State, u32)>),
    Exhausted,
    Stopped(&'static str),
}

/// What a search has done so far.
struct Ran {
    /// Layers completely expanded.
    depth: u32,
    expanded: u64,
    stored: u64,
    layouts: u64,
    /// The most bytes held at once: tables, layers and layouts.
    bytes: u64,
    layers: Vec<u64>,
    /// States by the moves made plus those still needed at least.
    by_length: Vec<u64>,
}

/// What a thread keeps between pieces.
struct Worker<'a> {
    room: Room<'a>,
    state: State,
    layout: Option<u64>,
    tag: u32,
    bytes: Vec<u8>,
    by_length: Vec<u64>,
}

/// A state waiting to be inserted.
struct Pending {
    number: u64,
    home: Option<Home>,
    /// See `LayerSearch::back`.
    back: u64,
    tag: u32,
    /// The moves to it plus those still needed at least.
    length: u32,
}

/// What the threads share while they expand a layer.
struct Task<'t, E> {
    aim: &'t dyn Aim,
    target: Option<u64>,
    layouts: &'t Layouts,
    round: &'t Round<E>,
    visited: &'t Visited,
    /// Moves to the states they find, and the most a solution may take.
    moves: u32,
    max_moves: u32,
    gauge: &'t Arc<AtomicU64>,
    /// The search fills in the moves of a solution already found.
    part: bool,
}

pub struct LayerSearch<'a> {
    rules: &'a Rules,
    codec: &'a Codec<'a>,
    options: LayerOptions<'a>,
    /// Ways the critters can stand.
    critters: u64,
    most_layouts: u64,
    /// `BACK_BITS`, or 0 if there is no room for them.
    back_bits: u32,
    /// Fish that no other is equal to.
    single: u64,
    began: Instant,
    last_report: Mutex<Instant>,
}

impl<'a> LayerSearch<'a> {
    /// An error if the room has too many critters to number its states.
    pub fn new(
        rules: &'a Rules,
        codec: &'a Codec<'a>,
        options: LayerOptions<'a>,
    ) -> Result<LayerSearch<'a>, String> {
        let critters = codec.critter_space().unwrap_or(u64::MAX);
        let layouts = |bits: u32| ((1 << bits) / critters).min(1 << 32);
        let with_back = layouts(64 - BACK_BITS);
        let (most_layouts, back_bits) = if with_back >= ENOUGH_LAYOUTS {
            (with_back, BACK_BITS)
        } else {
            (layouts(NUMBER_BITS), 0)
        };
        if most_layouts < FEWEST_LAYOUTS {
            return Err(format!(
                "{}: too many ways for the critters to stand, no search by layers",
                rules.level.name
            ));
        }
        Ok(LayerSearch {
            rules,
            codec,
            options,
            critters,
            most_layouts,
            back_bits,
            single: (0..rules.critters)
                .filter(|&c| rules.is_fish(c) && codec.equal_to(c).count() == 1)
                .fold(0, |set, c| set | 1 << c),
            began: Instant::now(),
            last_report: Mutex::new(Instant::now()),
        })
    }

    /// Looks for a shortest solution of at most `max_moves` moves.
    pub fn run(&self, start: &State, aim: &dyn Aim) -> LayerReport {
        let max_moves = self.options.max_moves;
        let (mut end, mut ran) = if self.options.tracked {
            self.search::<Tagged>(start, aim, max_moves, false)
        } else {
            self.search::<u64>(start, aim, max_moves, false)
        };
        if let Ended::Found(length, _) = end
            && !self.options.tracked
        {
            (end, ran) = self.search::<Tagged>(start, aim, length, false);
            assert!(!matches!(end, Ended::Exhausted), "a solution was lost");
        }
        let mut marks = Vec::new();
        let mut shorter = 0;
        for (length, &n) in ran.by_length.iter().enumerate().filter(|(_, n)| **n > 0) {
            marks.push((length as u32, shorter));
            shorter += n;
        }
        let mut growth = growth(&marks);
        let (end, bound) = match end {
            Ended::Found(length, middle) => match self.moves(start, aim, length, middle) {
                Ok(moves) => (End::Found(moves), length),
                Err(why) => (End::Stopped(why), length),
            },
            Ended::Exhausted => (End::Exhausted, max_moves + 1),
            Ended::Stopped(why) => {
                // Long solutions have states in the layers it did not get to.
                growth = 0.0;
                (End::Stopped(why), ran.depth + 1)
            }
        };
        LayerReport {
            report: Report {
                end,
                bound,
                progress: Progress {
                    f: ran.depth,
                    expanded: ran.expanded,
                    states: ran.stored,
                    layouts: ran.layouts,
                    bytes: ran.bytes,
                    seconds: self.began.elapsed().as_secs_f64(),
                },
                growth,
            },
            layers: ran.layers,
        }
    }

    /// The moves of a solution of this length. `middle` is a state on the way and its distance.
    fn moves(
        &self,
        start: &State,
        aim: &dyn Aim,
        length: u32,
        middle: Option<(State, u32)>,
    ) -> Result<Vec<Move>, &'static str> {
        let mut between = Vec::new();
        let mut fields = Fields::default();
        self.between(start, aim, length, middle, &mut fields, &mut between)?;
        assert_eq!(between.len() + 1, length as usize, "moves are missing");
        // Equal movers may have been swapped in the numbers, so every step is found again.
        let mut room = Room::new(self.rules);
        room.load(start);
        let mut out = Vec::new();
        let (mut bytes, mut want) = (Vec::new(), Vec::new());
        for next in &between {
            self.codec.layout(next, &mut want);
            let critters = self.codec.critters(next);
            let step = find_step(self.codec, &mut room, |room, outcome| {
                let s = &room.state;
                outcome == Outcome::Rest && self.codec.is_key(s, &want, critters, &mut bytes)
            });
            out.push(step.ok_or(LOST_WAY)?);
            room.commit();
        }
        let step = find_step(self.codec, &mut room, |room, outcome| {
            outcome == Outcome::Solved && aim.accepts_end(&room.state)
        });
        out.push(step.ok_or(LOST_WAY)?);
        Ok(out)
    }

    /// Adds the states strictly between `from` and the goal, `length` moves away. `middle` is one
    /// of them and its distance, if known. Every search halves the way, so they get small quickly.
    fn between(
        &self,
        from: &State,
        aim: &dyn Aim,
        length: u32,
        middle: Option<(State, u32)>,
        fields: &mut Fields,
        out: &mut Vec<State>,
    ) -> Result<(), &'static str> {
        if length < 2 {
            return Ok(());
        }
        let (state, at) = match middle {
            Some(m) => m,
            None => match self.search::<Tagged>(from, aim, length, true).0 {
                Ended::Found(n, Some(m)) if n == length => m,
                Ended::Stopped(why) => return Err(why),
                // Bounds take it for granted that nothing shares cells.
                _ if self.codec.overlaps() > 0 => return Err(LOST_WAY),
                _ => panic!("{}: lost a way of {length} moves", self.rules.level.name),
            },
        };
        let estimate = Estimate::toward(self.rules, self.codec, fields, &state);
        let reach = Reach {
            estimate: &estimate,
            to: &state,
        };
        self.between(from, &reach, at, None, fields, out)?;
        out.push(state.clone());
        self.between(&state, aim, length - at, None, fields, out)
    }

    /// One search. `part`: it fills in the moves of a solution already found.
    fn search<E: Entry>(
        &self,
        start: &State,
        aim: &dyn Aim,
        max_moves: u32,
        part: bool,
    ) -> (Ended, Ran) {
        let mut ran = Ran {
            depth: 0,
            expanded: 0,
            stored: 0,
            layouts: 0,
            bytes: 0,
            layers: Vec::new(),
            by_length: vec![0; max_moves as usize + 1],
        };
        let threads = self.options.threads.max(1);
        let layouts = Layouts::new(self.codec.layout_bytes);
        let mut bytes = Vec::new();
        let mut number = |s: &State| {
            self.codec.layout(s, &mut bytes);
            let (layout, tag) = layouts.intern(&bytes, || aim.tag(s));
            let critters = self.codec.critter_number(s);
            (layout as u64 * self.critters + critters, tag)
        };
        let (first, tag) = number(start);
        let target = aim.target().map(|s| number(s).0);
        let estimate = aim.estimate(start, tag);
        if estimate == NEVER || estimate > max_moves {
            return (Ended::Exhausted, ran);
        }
        let Some((mut visited, mut largest)) = self.first_table(threads, part) else {
            return (Ended::Stopped("no memory for the first table"), ran);
        };
        visited.insert(first, visited.home(first));
        visited.len.store(1, Relaxed);
        self.set_growth(&mut visited, largest);

        let gauge = Arc::new(AtomicU64::new(0));
        let mut workers: Vec<Worker> = (0..threads)
            .map(|_| Worker {
                room: Room::new(self.rules),
                state: self.rules.start.clone(),
                layout: None,
                tag: 0,
                bytes: Vec::new(),
                by_length: vec![0; max_moves as usize + 1],
            })
            .collect();
        workers[0].by_length[estimate as usize] = 1;
        let mut layer = vec![Piece::new(vec![E::new(first << self.back_bits, 0)], &gauge)];
        let middle = (max_moves / 2).max(1);
        let mut kept: Layer<E> = Vec::new();
        let end = loop {
            let size = states_in(&layer);
            if size > 0 {
                ran.layers.push(size);
            }
            // What is left at the bound is not at the goal, so it is too late for it.
            if size == 0 || ran.depth >= max_moves {
                break Ended::Exhausted;
            }
            let tagged = E::TRACKED && ran.depth == middle;
            if tagged {
                assert!(size <= u64::from(u32::MAX), "the middle layer is too large");
                kept = layer.clone();
            }
            let round = Round::new(std::mem::take(&mut layer), tagged);
            visited.begin_layer(ran.depth + 1, threads);
            let mut stop = None;
            let mut found = None;
            while round.left() > 0 && stop.is_none() && found.is_none() {
                stop = self.over_limit(&visited, part);
                if stop.is_none() && visited.len() >= visited.grow_at {
                    self.grow(&mut visited, &mut largest, &layouts);
                }
                if stop.is_none() && visited.needs_wide() {
                    let room = |g: &MemoryGuard| g.room().max(0) as u64;
                    let room = self.options.guard.map_or(u64::MAX, room);
                    let bytes = wide_bytes(visited.next_wide(), room, gauge.load(Relaxed));
                    if !bytes.is_some_and(|b| visited.add_wide(b, threads)) {
                        stop = Some("no memory for another table");
                    }
                }
                if stop.is_none() {
                    let task = Task {
                        aim,
                        target,
                        layouts: &layouts,
                        round: &round,
                        visited: &visited,
                        moves: ran.depth + 1,
                        max_moves,
                        gauge: &gauge,
                        part,
                    };
                    stop = self.expand(&task, &mut workers, &mut layer, ran.expanded);
                }
                let held = visited.bytes() + gauge.load(Relaxed) + layouts.memory() as u64;
                ran.bytes = ran.bytes.max(held);
                found = *round.found.lock().unwrap();
            }
            ran.expanded += round.expanded.load(Relaxed);
            if let Some(tag) = found {
                let on_the_way = (E::TRACKED && ran.depth >= middle).then(|| {
                    let number = tagged_state(&kept, tag) >> self.back_bits;
                    (self.state(number, &layouts), middle)
                });
                break Ended::Found(ran.depth + 1, on_the_way);
            }
            if let Some(why) = stop {
                break Ended::Stopped(why);
            }
            ran.depth += 1;
        };
        ran.stored = visited.len();
        ran.layouts = layouts.len() as u64;
        for w in &workers {
            for (all, n) in ran.by_length.iter_mut().zip(&w.by_length) {
                *all += n;
            }
        }
        (end, ran)
    }

    /// The first main table and the largest size it may grow to. `None` if there is no memory.
    fn first_table(&self, threads: usize, part: bool) -> Option<(Visited, u64)> {
        let space = self.most_layouts * self.critters;
        let main_space = |layouts: u64, bytes: u64| {
            let wanted = layouts.saturating_mul(self.critters).min(space);
            Visited::main_space_for(wanted, space, bytes)
        };
        if let Some(bytes) = self.options.table.filter(|_| !part) {
            if self
                .options
                .guard
                .is_some_and(|g| !g.can_grow(bytes as i64))
            {
                return None;
            }
            let table = Visited::new(main_space(ALL_LAYOUTS, bytes), space, bytes, 0)?;
            table.touch(threads);
            return Some((table, bytes));
        }
        let (smallest, largest) = self.options.sizes.unwrap_or_else(|| {
            // The largest divided until small. The last growth then needs little more than the
            // final table.
            let share = |g: &MemoryGuard| (g.room().max(1 << 20) as f64 * MAIN_SHARE) as u64;
            let largest = self.options.guard.map_or(u64::MAX, share);
            let mut smallest = largest;
            while smallest > FIRST_TABLE {
                smallest /= GROWTH;
            }
            (smallest, largest)
        });
        let table = Visited::new(main_space(FIRST_LAYOUTS, smallest), space, smallest, 0)?;
        Some((table, largest))
    }

    /// Works on the shares of a round on all threads until none is left, a limit is reached (then
    /// it returns the reason), the goal is found, or the tables need attention. Adds the pieces of
    /// the next layer to `next`. `expanded`: states of the layers before.
    fn expand<E: Entry>(
        &self,
        task: &Task<E>,
        workers: &mut [Worker<'a>],
        next: &mut Layer<E>,
        expanded: u64,
    ) -> Option<&'static str> {
        let round = task.round;
        round.pause.store(false, Relaxed);
        let threads = workers.len().min(round.left());
        let mut stop = None;
        if threads == 1 {
            next.extend(self.work(task, &mut workers[0]));
        } else {
            std::thread::scope(|scope| {
                // Every worker holds a sender; the channel closes when the last one is done.
                let (sender, done) = channel::<()>();
                let handles: Vec<_> = workers[..threads]
                    .iter_mut()
                    .map(|worker| {
                        let sender = sender.clone();
                        scope.spawn(move || {
                            let _sender = sender;
                            self.work(task, worker)
                        })
                    })
                    .collect();
                drop(sender);
                let pause = Duration::from_millis(50);
                while done.recv_timeout(pause) == Err(RecvTimeoutError::Timeout) {
                    if stop.is_none() {
                        stop = self.over_limit(task.visited, task.part);
                        if stop.is_some() {
                            round.pause.store(true, Relaxed);
                        }
                    }
                    self.tell(task, expanded);
                }
                for h in handles {
                    next.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
                }
            });
        }
        self.tell(task, expanded);
        if round.overflow.load(Relaxed) {
            stop = Some("too many layouts");
        }
        // A limit reached while the last pieces were expanded cuts nothing off.
        stop.filter(|_| round.left() > 0 || round.overflow.load(Relaxed))
    }

    /// Takes shares until the round is done or paused. Returns the new states.
    fn work<E: Entry>(&self, task: &Task<E>, w: &mut Worker<'a>) -> Layer<E> {
        let (round, visited) = (task.round, task.visited);
        let mut sink = Sink {
            open: Vec::new(),
            done: Vec::new(),
            gauge: task.gauge,
        };
        // One state has some dozens of successors at most, so it stays near BATCH.
        let mut pending: Vec<Pending> = Vec::with_capacity(BATCH * 2);
        let flush = |pending: &mut Vec<Pending>, sink: &mut Sink<E>, by_length: &mut [u64]| {
            let mut new = 0;
            for p in pending.drain(..) {
                if visited.insert(p.number, p.home) {
                    sink.push(E::new(p.number << self.back_bits | p.back, p.tag));
                    by_length[p.length as usize] += 1;
                    new += 1;
                }
            }
            visited.len.fetch_add(new, Relaxed);
        };
        while !round.pause.load(Relaxed) {
            let i = round.next.fetch_add(1, Relaxed);
            let Some(share) = round.shares.get(i) else {
                break;
            };
            let piece = share.piece.lock().unwrap().take().unwrap();
            for (k, &e) in piece.entries.iter().enumerate() {
                let tag = share.first_tag.map_or(e.tag(), |first| first + k as u32);
                if self.successors(task, w, e.state(), tag, &mut pending) {
                    *round.found.lock().unwrap() = Some(tag);
                    round.pause.store(true, Relaxed);
                    break;
                }
                if pending.len() >= BATCH {
                    flush(&mut pending, &mut sink, &mut w.by_length);
                }
            }
            flush(&mut pending, &mut sink, &mut w.by_length);
            round
                .expanded
                .fetch_add(piece.entries.len() as u64, Relaxed);
            if visited.len() >= visited.grow_at || visited.needs_wide() {
                round.pause.store(true, Relaxed);
            }
        }
        sink.finish()
    }

    /// Adds the states one move from this one to `pending`, those worth keeping. True if a move
    /// leads to the goal.
    ///
    /// The same tests in the same order as in A* (`Search::take`), but the move back to where the
    /// state was reached from is left out: that state is known.
    #[inline]
    fn successors<E: Entry>(
        &self,
        task: &Task<E>,
        w: &mut Worker<'a>,
        state: u64,
        tag: u32,
        pending: &mut Vec<Pending>,
    ) -> bool {
        let number = state >> self.back_bits;
        let skip = state & ((1 << self.back_bits) - 1);
        self.load(task.layouts, w, number);
        for c in 0..self.rules.critters {
            for d in Dir::ALL {
                if skip == move_code(c, d) {
                    continue;
                }
                let mut tried = Some(w.room.step(c, d));
                while let Some(outcome) = tried {
                    let next = match outcome {
                        Outcome::Solved if task.aim.accepts_end(&w.room.state) => {
                            w.room.undo();
                            return true;
                        }
                        Outcome::Rest => {
                            let next = self.successor(task, w, number);
                            next.map(|(number, length)| (number, length, self.back(w, c, d)))
                        }
                        _ => None,
                    };
                    if outcome != Outcome::Blocked {
                        w.room.undo();
                    }
                    if let Some((number, length, back)) = next {
                        if task.target == Some(number) {
                            return true;
                        }
                        let home = task.visited.home(number);
                        pending.push(Pending {
                            number,
                            home,
                            back,
                            tag,
                            length,
                        });
                    }
                    tried = w.room.turned(c, d);
                }
            }
        }
        false
    }

    /// The code of the move that takes back the last one, 0 if there is none. A fish that swam
    /// without moving anything or taking a star can: its old place is empty, and all else stands
    /// as it did there. Two equal fish may swap their numbers, so theirs would not say which.
    #[inline]
    fn back(&self, w: &Worker<'a>, c: usize, d: Dir) -> u64 {
        let alone = w.room.changed() == 1 << c && w.room.state.stars == w.room.base().stars;
        if self.back_bits > 0 && alone && self.single >> c & 1 != 0 && w.room.is_plain() {
            move_code(c, d.opposite())
        } else {
            0
        }
    }

    /// The number of the state the room has come to from the one numbered `from`, and the length a
    /// solution through it has at least. `None` if that is too long.
    #[inline]
    fn successor<E: Entry>(
        &self,
        task: &Task<E>,
        w: &mut Worker<'a>,
        from: u64,
    ) -> Option<(u64, u32)> {
        let s = &w.room.state;
        let length = |e: u32| Some(task.moves + e).filter(|&n| e != NEVER && n <= task.max_moves);
        let items = !((1u64 << self.rules.critters) - 1);
        let plain = w.room.is_plain();
        if !plain && !self.codec.holds(s) {
            return None;
        }
        if plain && w.room.changed() & items == 0 && s.stars == w.room.base().stars {
            let length = length(task.aim.estimate(s, w.tag))?;
            let layout = from - from % self.critters;
            return Some((layout + self.codec.critter_number(s), length));
        }
        let mut least = length(task.aim.estimate(s, 0))?;
        self.codec.layout(s, &mut w.bytes);
        let (layout, tag) = task.layouts.intern(&w.bytes, || task.aim.tag(s));
        if layout as u64 >= self.most_layouts {
            task.round.overflow.store(true, Relaxed);
            task.round.pause.store(true, Relaxed);
            return None;
        }
        if tag != 0 {
            least = length(task.aim.estimate(s, tag))?;
        }
        let number = layout as u64 * self.critters + self.codec.critter_number(s);
        Some((number, least))
    }

    /// Puts a state into the worker's room.
    #[inline]
    fn load(&self, layouts: &Layouts, w: &mut Worker<'a>, number: u64) {
        let (layout, critters) = (number / self.critters, number % self.critters);
        if w.layout == Some(layout) && w.state.odd.is_empty() {
            self.codec.place_critter_number(critters, &mut w.state);
            w.room.load_critters(&w.state);
        } else {
            w.tag = layouts.get(layout as u32, &mut w.bytes);
            self.codec.place_layout(&w.bytes, &mut w.state);
            self.codec.place_critter_number(critters, &mut w.state);
            self.codec.place_odd(&w.bytes, &mut w.state);
            w.room.load(&w.state);
            w.layout = Some(layout);
        }
    }

    /// The state with this number.
    fn state(&self, number: u64, layouts: &Layouts) -> State {
        let mut s = self.rules.start.clone();
        let mut bytes = Vec::new();
        layouts.get((number / self.critters) as u32, &mut bytes);
        self.codec.place_layout(&bytes, &mut s);
        self.codec
            .place_critter_number(number % self.critters, &mut s);
        self.codec.place_odd(&bytes, &mut s);
        s
    }

    /// Moves the states into a larger main table, made for the layouts to be expected once it is
    /// full.
    fn grow(&self, visited: &mut Visited, largest: &mut u64, layouts: &Layouts) {
        let old = visited.main().bytes();
        let mut main = old.saturating_mul(GROWTH).min(*largest);
        if let Some(g) = self.options.guard {
            main = main.min((g.room().max(0) as f64 * 0.9) as u64);
        }
        // Layouts grow no faster than states do, and a state takes two bytes or more. The numbers
        // of the layouts run a little ahead of their count.
        let more = (main as f64 / 2.0 / visited.len() as f64).max(1.0);
        let expected = (layouts.len() as f64 * 1.1 * more) as u64 + FIRST_LAYOUTS;
        let space = self.most_layouts * self.critters;
        let wanted = expected.saturating_mul(self.critters).min(space);
        let new = (main >= old / 2 * 3).then(|| {
            let main_space = Visited::main_space_for(wanted, space, main);
            let wide = if main >= 64 << 20 { main / 16 } else { 0 };
            Visited::new(main_space, space, main, wide)
        });
        match new.flatten() {
            Some(mut new) => {
                new.take_over(visited, self.options.threads.max(1));
                *visited = new;
            }
            // No room. The wide tables take what no longer fits.
            None => *largest = old,
        }
        self.set_growth(visited, *largest);
    }

    /// Sets when the main table grows next. When it no longer may, it can start to forget.
    fn set_growth(&self, visited: &mut Visited, largest: u64) {
        let main = visited.main();
        visited.grow_at = if main.bytes() / 2 * 3 <= largest {
            (main.slots() as f64 * CROWDED) as u64
        } else {
            u64::MAX
        };
        if visited.grow_at == u64::MAX && self.options.forget {
            visited.forget(self.options.threads.max(1));
        }
    }

    /// Why to stop now, if so. A solution once found gets its moves whatever the time and the
    /// number of states.
    fn over_limit(&self, visited: &Visited, part: bool) -> Option<&'static str> {
        if !part && visited.len() >= self.options.max_states {
            return Some("states");
        }
        if !part && self.options.time.is_some_and(|t| self.began.elapsed() >= t) {
            return Some("time");
        }
        self.options.guard.and_then(MemoryGuard::should_stop)
    }

    /// Reports the progress if it is due. `expanded`: states of the layers before.
    fn tell<E: Entry>(&self, task: &Task<E>, expanded: u64) {
        let Some(report) = self.options.progress.filter(|_| !task.part) else {
            return;
        };
        let mut last = self.last_report.lock().unwrap();
        if last.elapsed() < Duration::from_secs(1) {
            return;
        }
        *last = Instant::now();
        report(&Progress {
            f: task.moves,
            expanded: expanded + task.round.expanded.load(Relaxed),
            states: task.visited.len(),
            layouts: task.layouts.len() as u64,
            bytes: task.visited.bytes() + task.gauge.load(Relaxed) + task.layouts.memory() as u64,
            seconds: self.began.elapsed().as_secs_f64(),
        });
    }
}

/// A move as a number from 1 to 32.
fn move_code(c: usize, d: Dir) -> u64 {
    (c * 4 + d as usize + 1) as u64
}

/// The size of the next wide table: as planned, or what is left of the `room` once the layers, now
/// of `layers` bytes, may grow by a quarter. `None` if that is too little.
fn wide_bytes(planned: u64, room: u64, layers: u64) -> Option<u64> {
    let spare = room.saturating_sub(layers / 4);
    if planned <= spare {
        Some(planned)
    } else {
        (spare >= SMALLEST_WIDE).then_some(spare)
    }
}
