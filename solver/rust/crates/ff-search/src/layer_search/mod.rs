//! Breadth-first search within a known solution length (solver/docs/050): for
//! levels whose A* search does not fit into memory. Not in C#.
//!
//! The question is "is there a solution of at most `bound` moves?". The search goes
//! layer by layer from the start and drops every state that provably cannot be
//! solved within the bound, by the same admissible estimates as A*. The first
//! solution it meets is a shortest one, and an empty layer proves that there is
//! none. With the bound one below a known solution, that proves the known one
//! shortest.
//!
//! **A turn is part of the step after it.** A fish turns only to step the way it then
//! faces, and the turn can wait until just before that step. So the search makes the
//! two at once, a *leap* over a layer, and stores no state for the turn alone.
//! And if two states differ only in how the fish face, the later one is dropped when
//! turning the fish of the earlier one gets there as soon. With two fish that is
//! always so, unless both are reached in the same layer (solver/docs/051). It leaves
//! about a quarter of the states.
//!
//! What else makes it small, some 3-6 bytes per state where A* needs 22-25:
//!
//! - a state is one integer ([`number`]), and the visited set stores only the part
//!   of it that its position does not tell ([`table`]). The set is exact.
//! - no state keeps its cost, parent or estimate. Costs follow from the layer. For
//!   the path, the states of the current layer carry the number of their ancestor
//!   in one middle layer, and small searches then fill in the rest.
//! - only the current and the next layer are kept as lists, and what the leaps reach in
//!   the one after that.
//!
//! All threads expand and insert at once, so the order within a layer varies from
//! run to run. The length found, every proof and the states in every layer do not.
//! `tests/layer_search.rs` compares every layer with a plain search on A*'s own keys.

pub mod number;
mod table;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ff_physics::{Level, ModelState, Room};

use crate::exit_heuristic::ExitHeuristic;
use crate::level_reduction::LevelReduction;
use crate::memory_guard::{Lease, MemoryGuard};
use crate::relaxed_distance::RelaxedDistance;
use crate::solver::{ProgressFn, group, move_code, move_symbols, reversal_of};
use crate::stuck_detector::{CACHE_BYTE_LIMIT, Probe, StuckDetector, Verdict};
use number::StateNumber;
use table::{Home, Visited};

/// Bits of a state's number; the move it was first reached by is kept above them.
const NUMBER_BITS: u32 = 56;
/// States per piece of a layer, the unit of work for a thread.
const PIECE: usize = 4096;
/// Inserts a thread collects, so that their memory is on its way when they run.
const BATCH: usize = 64;
const FIRST_TABLE: u64 = 4 << 20;
const GROWTH: u64 = 4;
/// The main table grows once it is this full, if it still may.
const CROWDED: f64 = 0.8;
/// Share of the free memory for the main table. The rest is for the layers, the
/// item layouts and the wide tables.
const MAIN_SHARE: f64 = 0.7;
/// Item layouts the first main table is made for.
const FIRST_LAYOUTS: u64 = 1 << 14;
/// The default of [`LayerOptions::main_layouts`]: hanoi has 2.1 M layouts in 7 G states.
const ALL_LAYOUTS: u64 = 5 << 19;
/// When memory runs short, a wide table may be smaller than planned, down to this.
const SMALLEST_WIDE: u64 = 64 << 20;
/// What the stuck-item rule may remember: this part of the memory left, but no more than
/// so many bytes. steel has 506 thousand item layouts and 8 KB for each.
const VERDICTS_SHARE: i64 = 4;
const MOST_VERDICTS: i64 = 4 << 30;

#[derive(Clone)]
pub struct LayerOptions {
    /// Look for solutions of at most this many moves.
    pub bound: i32,
    pub threads: usize,
    /// Stops the search when the machine runs out of memory, and sizes the tables.
    pub memory: Option<Arc<MemoryGuard>>,
    /// Stop after this many expanded states.
    pub max_nodes: i64,
    pub time_limit: Option<Duration>,
    pub progress: Option<ProgressFn>,
    /// How often to call `progress`, in seconds.
    pub progress_seconds: f64,
    /// The stuck-item rule and its distances (docs/020, docs/021).
    pub detect_stuck: bool,
    pub stuck_distances: bool,
    /// States stored before the stuck-item rule is given up if it has had no
    /// effect; 0 keeps it on throughout.
    pub stuck_probation: u64,
    /// Store states differing only in which identical item stands where as one (docs/022).
    pub merge_identical_items: bool,
    /// Skip the symbol that undoes the last fast move (docs/028). It leads back to
    /// where the state came from, so this saves time and changes nothing else.
    pub skip_reversals: bool,
    /// First and largest size of the main table in bytes, instead of by the free
    /// memory (tests).
    pub table_bytes: Option<(u64, u64)>,
    /// Make a main table of this many bytes at the start and keep it. While a table
    /// grows, the old and the new one exist side by side; this is for searches that
    /// have no room for that.
    pub main_table: Option<u64>,
    /// Item layouts `main_table` is made for, at least. It is never made again for
    /// more, and the states of later layouts go to the wide tables, at almost twice
    /// the bytes. But one bit more per key costs a 16 GB table some 7 % of its keys.
    pub main_layouts: u64,
    /// With `main_table`: once it is full, it forgets its oldest states for new ones
    /// (solver/docs/053). A state reached again after that is searched again, so this
    /// takes longer and `stored` counts some states twice. Outcome and length stay right.
    pub forget: bool,
}

impl Default for LayerOptions {
    fn default() -> LayerOptions {
        LayerOptions {
            bound: 0,
            threads: 1,
            memory: None,
            max_nodes: 20_000_000,
            time_limit: None,
            progress: None,
            progress_seconds: 1.0,
            detect_stuck: true,
            stuck_distances: true,
            stuck_probation: 1 << 20,
            merge_identical_items: true,
            skip_reversals: true,
            table_bytes: None,
            main_table: None,
            main_layouts: ALL_LAYOUTS,
            forget: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// `moves` is a shortest solution.
    Solved,
    /// No solution has at most `bound` moves.
    Exhausted,
    /// A limit was reached.
    Stopped,
}

#[derive(Clone, Debug)]
pub struct LayerResult {
    pub outcome: Outcome,
    pub status: String,
    pub moves: Option<String>,
    /// Every solution has at least this many moves.
    pub least_moves: i32,
    pub expanded: u64,
    pub generated: u64,
    pub stored: u64,
    /// Sizes of the layers, from the start.
    pub layers: Vec<u64>,
    /// Distinct item layouts.
    pub layouts: u64,
    /// The most bytes held at once: tables, layers and item layouts.
    pub bytes: u64,
    pub elapsed: Duration,
}

/// Searches for a solution of at most `options.bound` moves. An error if the
/// level's states cannot be numbered.
pub fn solve(
    level: &Arc<Level>,
    reduction: &LevelReduction,
    options: &LayerOptions,
) -> ff_physics::Result<LayerResult> {
    let mobile = &reduction.mobile_models;
    let numbers = StateNumber::new(level, mobile, options.merge_identical_items, NUMBER_BITS)
        .map_err(ff_physics::Error::InvalidOperation)?;
    let room = Room::new(Arc::clone(level))?;
    let symbols = move_symbols(level, &room)?;
    let mut stuck = StuckDetector::new(level, reduction, mobile)?;
    stuck.set_canonical(options.merge_identical_items);
    let fish = (0..symbols.len())
        .map(|s| {
            let model = level.units[s / 4].model;
            Some((mobile.iter().position(|&m| m == model)?, numbers.fish_of(model)?))
        })
        .collect();
    let mut search = Search {
        level,
        reduction,
        options,
        symbols,
        fish,
        heuristic: ExitHeuristic::new(level, reduction),
        stuck,
        stuck_on: options.detect_stuck,
        stuck_effects: AtomicU64::new(0),
        numbers,
        workers: Vec::new(),
        lease: options.memory.as_ref().map(MemoryGuard::register),
        started: Instant::now(),
        next_report: options.progress_seconds,
        rebuilding: false,
    };
    Ok(search.solve(&room))
}

/// A state of a layer, 12 bytes.
#[derive(Clone, Copy)]
#[repr(C, packed(4))]
struct Entry {
    /// The state's number, and above it the code of the move it was reached by.
    state: u64,
    /// After the middle layer: the number of the state's ancestor there.
    tag: u32,
}

impl Entry {
    fn new(number: u64, move_code: u8, tag: u32) -> Entry {
        Entry { state: number | (u64::from(move_code) << NUMBER_BITS), tag }
    }

    fn number(self) -> u64 {
        self.state & ((1 << NUMBER_BITS) - 1)
    }

    fn move_code(self) -> u8 {
        (self.state >> NUMBER_BITS) as u8
    }
}

/// Part of a layer. `gauge` counts the bytes of all pieces alive.
struct Piece {
    entries: Vec<Entry>,
    gauge: Arc<AtomicU64>,
}

impl Piece {
    fn new(entries: Vec<Entry>, gauge: &Arc<AtomicU64>) -> Arc<Piece> {
        let piece = Piece { entries, gauge: Arc::clone(gauge) };
        gauge.fetch_add(piece.bytes(), Relaxed);
        Arc::new(piece)
    }

    fn bytes(&self) -> u64 {
        (self.entries.capacity() * size_of::<Entry>()) as u64
    }
}

impl Drop for Piece {
    fn drop(&mut self) {
        self.gauge.fetch_sub(self.bytes(), Relaxed);
    }
}

/// Collects one thread's new states into pieces.
struct Sink<'a> {
    open: Vec<Entry>,
    done: Vec<Arc<Piece>>,
    gauge: &'a Arc<AtomicU64>,
}

impl Sink<'_> {
    #[inline]
    fn push(&mut self, entry: Entry) {
        if self.open.len() == self.open.capacity() {
            self.make_room();
        }

        self.open.push(entry);
    }

    /// Doubles the first piece up to its full size, so that small layers stay small.
    fn make_room(&mut self) {
        if self.open.len() >= PIECE {
            self.done.push(Piece::new(std::mem::take(&mut self.open), self.gauge));
        }

        let more = if self.done.is_empty() { self.open.len().max(PIECE / 64) } else { PIECE };
        self.open.reserve_exact(more);
    }

    fn finish(mut self) -> Vec<Arc<Piece>> {
        if !self.open.is_empty() {
            self.open.shrink_to_fit();
            self.done.push(Piece::new(self.open, self.gauge));
        }

        self.done
    }
}

fn states_in(pieces: &[Arc<Piece>]) -> u64 {
    pieces.iter().map(|p| p.entries.len() as u64).sum()
}

/// A piece to be worked on.
struct Share {
    /// Taken by the thread that does.
    piece: Mutex<Option<Arc<Piece>>>,
    /// Leaps of the last round reached its states, which are only now stored, if they
    /// are new. Otherwise its states are to be expanded.
    landing: bool,
    /// What its first state is called by a tag, if tags refer to it.
    first_tag: Option<u64>,
}

/// A round: the work that fills one layer.
struct Round {
    shares: Vec<Share>,
    /// States to expand: the layer before the one being filled.
    size: u64,
    /// The next share to take.
    next: AtomicUsize,
    /// States expanded, and successors simulated, so far.
    expanded: AtomicU64,
    generated: AtomicU64,
    /// Sends every thread home after its current piece.
    pause: AtomicBool,
    /// The tag of a state from which a step reached the goal.
    found: Mutex<Option<u32>>,
    /// The same for a leap. A step may still be shorter.
    leapt: Mutex<Option<u32>>,
}

impl Round {
    /// The pieces are freed one by one. `first_tag` is that of the first state of `layer`.
    fn new(landing: Vec<Arc<Piece>>, layer: Vec<Arc<Piece>>, mut first_tag: Option<u64>) -> Round {
        let size = states_in(&layer);
        let mut shares = Vec::with_capacity(landing.len() + layer.len());
        for piece in landing {
            shares.push(Share { piece: Mutex::new(Some(piece)), landing: true, first_tag: None });
        }

        for piece in layer {
            let next = first_tag.map(|t| t + piece.entries.len() as u64);
            shares.push(Share { piece: Mutex::new(Some(piece)), landing: false, first_tag });
            first_tag = next;
        }

        Round {
            shares,
            size,
            next: AtomicUsize::new(0),
            expanded: AtomicU64::new(0),
            generated: AtomicU64::new(0),
            pause: AtomicBool::new(false),
            found: Mutex::new(None),
            leapt: Mutex::new(None),
        }
    }

    /// Shares no thread has taken yet.
    fn left(&self) -> usize {
        self.shares.len().saturating_sub(self.next.load(Relaxed))
    }
}

/// The states of the middle layer and of the one before it, kept so that a tag can be
/// turned back into a state. It takes both, as a leap may pass over the middle layer.
#[derive(Default)]
struct Middle {
    pieces: Vec<Arc<Piece>>,
    /// The tag of the first state of each piece.
    first: Vec<u64>,
    /// States so far, and how many of them are of the layer before the middle.
    size: u64,
    before: u64,
}

impl Middle {
    /// Adds a layer and returns the tag of its first state.
    fn add(&mut self, layer: &[Arc<Piece>]) -> u64 {
        self.before = self.size;
        for p in layer {
            self.first.push(self.size);
            self.size += p.entries.len() as u64;
        }

        assert!(self.size <= u64::from(u32::MAX), "layer search: the middle layers are too large to number");
        self.pieces.extend(layer.iter().cloned());
        self.before
    }

    /// The state a tag stands for, and whether it is of the last layer added.
    fn state(&self, tag: u32) -> (u64, bool) {
        let tag = u64::from(tag);
        let i = self.first.partition_point(|&f| f <= tag) - 1;
        (self.pieces[i].entries[(tag - self.first[i]) as usize].number(), tag >= self.before)
    }
}

#[derive(Clone, Copy)]
enum Goal {
    Solved,
    State(u64),
}

/// One search: from a state to a goal.
struct Job {
    start: u64,
    goal: Goal,
    /// Look for paths of at most this many moves.
    bound: i32,
    /// The level has to be solved within this many moves from `start`.
    solved_within: i32,
    /// The layer the tags refer to, at least 1.
    middle: i32,
}

impl Job {
    /// The state a tag stands for, and its distance from the start. `depth` is that of
    /// the layer expanded last.
    fn ancestor(&self, middle: &Middle, tag: u32, depth: i32) -> Option<(u64, i32)> {
        let last = depth.min(self.middle);
        (last >= self.middle - 1).then(|| {
            let (state, of_last) = middle.state(tag);
            (state, if of_last { last } else { last - 1 })
        })
    }
}

enum End {
    /// The goal is this many moves away. The last state on the way there up to the
    /// middle layer and its distance, if the path is longer than that.
    Found(i32, Option<(u64, i32)>),
    Exhausted,
    Stopped(String),
}

struct Ran {
    end: End,
    /// Layers completely expanded.
    depth: i32,
    expanded: u64,
    generated: u64,
    stored: u64,
    bytes: u64,
    layers: Vec<u64>,
}

struct Search<'a> {
    level: &'a Arc<Level>,
    reduction: &'a LevelReduction,
    options: &'a LayerOptions,
    symbols: Vec<char>,
    /// Per symbol, the key slot and the [`StateNumber`] index of the fish it moves.
    fish: Vec<Option<(usize, usize)>>,
    heuristic: ExitHeuristic,
    stuck: StuckDetector,
    stuck_on: bool,
    /// Estimates the stuck-item rule changed, dead ends included.
    stuck_effects: AtomicU64,
    numbers: StateNumber,
    workers: Vec<Worker>,
    lease: Option<Lease>,
    started: Instant,
    /// When the next progress line is due.
    next_report: f64,
    /// A solution was found; what is left is to fill in its moves.
    rebuilding: bool,
}

/// What a thread keeps between pieces.
struct Worker {
    room: Room,
    /// The wide key of the state being expanded, and the layout whose items it holds.
    wide: Vec<u8>,
    layout: Option<u32>,
    child_wide: Vec<u8>,
    undo: Vec<ModelState>,
    probe: Probe,
    scratch: Vec<u8>,
}

/// A state waiting to be inserted.
struct Pending {
    number: u64,
    home: Option<Home>,
    move_code: u8,
    tag: u32,
    /// For the layer after the one being filled.
    leap: bool,
}

/// What the threads share while they expand a layer.
#[derive(Clone, Copy)]
struct Task<'a> {
    job: &'a Job,
    /// For a [`Goal::State`], the [`Search::distances_to`] it.
    target: &'a [(usize, RelaxedDistance)],
    round: &'a Round,
    visited: &'a Visited,
    depth: i32,
    gauge: &'a Arc<AtomicU64>,
}

/// What undoes the last move before the next symbol is tried.
#[derive(Clone, Copy)]
enum Undo {
    Nothing,
    Fish(usize),
    Mobile,
}

impl Search<'_> {
    fn solve(&mut self, room: &Room) -> LayerResult {
        let mut result = LayerResult {
            outcome: Outcome::Solved,
            status: "solved".to_string(),
            moves: Some(String::new()),
            least_moves: 0,
            expanded: 0,
            generated: 0,
            stored: 1,
            layers: vec![1],
            layouts: 1,
            bytes: 0,
            elapsed: Duration::ZERO,
        };
        if room.is_solved() {
            return result;
        }

        let bound = self.options.bound;
        let middle = (bound / 2).max(1);
        let start = self.numbers.encode(room.models(), &mut Vec::new());
        let ran = self.run(&Job { start, goal: Goal::Solved, bound, solved_within: bound, middle });
        (result.outcome, result.status, result.moves, result.least_moves) = match ran.end {
            End::Found(length, ancestor) => {
                // The tables are gone by now, and these searches need far less.
                self.rebuilding = true;
                match self.path(start, Goal::Solved, length, length, ancestor) {
                    Ok(path) => {
                        let moves = self.moves_along(start, &path);
                        assert_eq!(moves.len(), length as usize, "layer search: moves are missing");
                        (Outcome::Solved, "solved".into(), Some(moves), length)
                    }
                    Err(why) => {
                        let status = format!("solvable in {length} moves, but no room to rebuild them: {why}");
                        (Outcome::Stopped, status, None, length)
                    }
                }
            }
            End::Exhausted => (Outcome::Exhausted, format!("no solution within {bound} moves"), None, bound + 1),
            End::Stopped(why) => (Outcome::Stopped, why, None, ran.depth + 1),
        };
        result.expanded = ran.expanded;
        result.generated = ran.generated;
        result.stored = ran.stored;
        result.layers = ran.layers;
        while result.layers.last() == Some(&0) {
            result.layers.pop();
        }

        result.layouts = self.numbers.layouts();
        result.bytes = ran.bytes;
        result.elapsed = self.started.elapsed();
        result
    }

    /// The states strictly between `from` and the goal, `length` moves away, each one
    /// step from the last, with or without a turn. `middle` is one of them and its
    /// distance, if known. Every search halves the way, so they get small quickly, and
    /// no layer has to be kept.
    ///
    /// A state on the way is stored in these searches too: what would keep it out, or
    /// an earlier state that differs only by turns, would have done so in the first.
    fn path(
        &mut self,
        from: u64,
        goal: Goal,
        length: i32,
        solved_within: i32,
        middle: Option<(u64, i32)>,
    ) -> Result<Vec<u64>, String> {
        if length <= 1 {
            return Ok(Vec::new());
        }

        let (state, at) = match middle.filter(|&(_, at)| at > 0) {
            Some(m) => m,
            None => {
                // Rounded up, so that from three moves on the layer before it is not the start.
                let job = Job { start: from, goal, bound: length, solved_within, middle: (length + 1) / 2 };
                match self.run(&job).end {
                    End::Found(moves, Some(middle)) if moves == length => middle,
                    End::Stopped(why) => return Err(why),
                    _ => panic!("layer search: lost a path of {length} moves"),
                }
            }
        };
        if at == 0 {
            assert_eq!(length, 2, "layer search: a step of {length} moves");
            return Ok(Vec::new());
        }

        let mut path = self.path(from, Goal::State(state), at, solved_within, None)?;
        path.push(state);
        path.extend(self.path(state, goal, length - at, solved_within - at, None)?);
        Ok(path)
    }

    /// The moves from `start` through the states of `path` to a solved room.
    fn moves_along(&mut self, start: u64, path: &[u64]) -> String {
        let mut w = self.workers.pop().unwrap_or_else(|| self.new_worker());
        let mut moves = String::new();
        let mut from = start;
        for next in path.iter().copied().map(Some).chain([None]) {
            self.load(&mut w, from);
            // One symbol, or the same one twice: a turn and the step.
            let mut leads_there = |symbol: char, times: usize| {
                w.room.restore_mobile_from(&w.undo, &self.reduction.mobile_models);
                if !(0..times).all(|_| w.room.apply_move(symbol)) {
                    return false;
                }

                match (w.room.is_solved(), next) {
                    (solved, None) => solved,
                    (true, Some(_)) => false,
                    (false, Some(next)) => {
                        self.estimate(&w.room).is_some() && self.numbers.encode(w.room.models(), &mut w.scratch) == next
                    }
                }
            };
            let (symbol, times) = [1, 2]
                .into_iter()
                .flat_map(|times| self.symbols.iter().map(move |&symbol| (symbol, times)))
                .find(|&(symbol, times)| leads_there(symbol, times))
                .unwrap_or_else(|| panic!("layer search: move {} is missing", moves.len() + 1));
            moves.extend(std::iter::repeat_n(symbol, times));
            from = next.unwrap_or(from);
        }

        moves
    }

    fn run(&mut self, job: &Job) -> Ran {
        let mut ran =
            Ran { end: End::Exhausted, depth: 0, expanded: 0, generated: 0, stored: 1, bytes: 0, layers: Vec::new() };
        let threads = self.options.threads.max(1);
        while self.workers.len() < threads {
            self.workers.push(self.new_worker());
        }

        // Sizes of the main table: the largest this run may use, divided by GROWTH
        // until small. The last growth then needs little more than the final table.
        let at_once = self.options.main_table.filter(|_| !self.rebuilding);
        let sizes = at_once.map(|bytes| (bytes, bytes)).or(self.options.table_bytes);
        let (first, mut cap) = sizes.unwrap_or_else(|| {
            let cap = self.lease.as_ref().map_or(u64::MAX, |l| (l.room() as f64 * MAIN_SHARE) as u64);
            let mut first = cap;
            while first > FIRST_TABLE {
                first /= GROWTH;
            }

            (first, cap)
        });
        let space = self.numbers.space();
        let layouts = if at_once.is_some() { self.options.main_layouts } else { FIRST_LAYOUTS };
        let wanted = layouts.saturating_mul(self.numbers.fish_space()).min(space);
        let main_space = Visited::main_space_for(wanted, space, first);
        let room = at_once.is_none() || self.lease.as_ref().is_none_or(|l| l.can_grow(first as i64));
        let kin = self.numbers.facing_bits();
        let table = if room { Visited::new(main_space, space, first, 0, kin) } else { None };
        let Some(mut visited) = table else {
            ran.end = End::Stopped("memory limit reached (no room for the first table)".into());
            return ran;
        };
        if at_once.is_some() {
            visited.touch(threads);
            if self.options.forget {
                visited.forget();
            }
        }

        visited.insert(job.start, visited.home(job.start));
        visited.len.store(1, Relaxed);
        set_growth(&mut visited, cap);

        let target = match job.goal {
            Goal::Solved => Vec::new(),
            Goal::State(state) => self.distances_to(state),
        };
        let gauge = Arc::new(AtomicU64::new(0));
        // The current layer, at `ran.depth`, and what leaps have reached in the next one.
        let mut layer = vec![Piece::new(vec![Entry::new(job.start, 0, 0)], &gauge)];
        let mut landing: Vec<Arc<Piece>> = Vec::new();
        let mut middle = Middle::default();
        loop {
            // A layer can be empty when a later one is not: every step may take a turn.
            let size = states_in(&layer);
            ran.layers.push(size);

            // What is left at the bound is not at the goal, so it is too late for it.
            if (size == 0 && landing.is_empty()) || ran.depth >= job.bound {
                return ran;
            }

            let is_tagged = (job.middle - 1..=job.middle).contains(&ran.depth);
            let first_tag = is_tagged.then(|| middle.add(&layer));
            let round = Round::new(std::mem::take(&mut landing), std::mem::take(&mut layer), first_tag);
            visited.begin_layer(ran.depth as u32 + 1, threads);

            if self.stuck_on
                && self.options.stuck_probation > 0
                && ran.stored > self.options.stuck_probation
                && self.stuck_effects.load(Relaxed) == 0
            {
                self.stuck_on = false;
            }

            while round.left() > 0 {
                // A larger table comes first.
                self.limit_verdicts(visited.len() >= visited.grow_at || visited.needs_wide());
                self.stuck.trim_if_full();
                let mut stop = self.over_limit(ran.expanded + round.expanded.load(Relaxed), &visited, &gauge);
                if stop.is_none() && visited.len() >= visited.grow_at {
                    self.grow(&mut visited, &mut cap);
                    set_growth(&mut visited, cap);
                }

                if stop.is_none() && visited.needs_wide() {
                    let room = self.lease.as_ref().map_or(u64::MAX, |l| l.room().max(0) as u64);
                    let bytes = wide_bytes(visited.next_wide(), room, gauge.load(Relaxed));
                    if !bytes.is_some_and(|b| visited.add_wide(b, threads)) {
                        stop = Some("memory limit reached (no room for another table)".into());
                    }
                }

                if stop.is_none() {
                    stop = self.expand(job, &target, &round, &visited, &ran, &gauge, (&mut layer, &mut landing));
                }

                ran.bytes = ran.bytes.max(self.bytes(&visited, &gauge));
                ran.stored = visited.len();
                let found = *round.found.lock().expect("a live lock");
                if found.is_some() || stop.is_some() {
                    ran.expanded += round.expanded.load(Relaxed);
                    ran.generated += round.generated.load(Relaxed);
                    ran.end = match (found, stop) {
                        (Some(tag), _) => End::Found(ran.depth + 1, job.ancestor(&middle, tag, ran.depth)),
                        (None, why) => End::Stopped(why.expect("a reason to stop")),
                    };
                    return ran;
                }
            }

            ran.expanded += round.size;
            ran.generated += round.generated.load(Relaxed);
            // No step got there in one move less.
            if let Some(tag) = *round.leapt.lock().expect("a live lock") {
                ran.end = End::Found(ran.depth + 2, job.ancestor(&middle, tag, ran.depth));
                return ran;
            }

            ran.depth += 1;
        }
    }

    /// Works on the shares of a round on all threads until none is left, a limit is
    /// reached (then it returns the reason), the goal is found, or the tables need
    /// attention. The pieces of the next layer go to `layer`, what leaps reach in the
    /// one after it to `landing`.
    #[allow(clippy::too_many_arguments)]
    fn expand(
        &mut self,
        job: &Job,
        target: &[(usize, RelaxedDistance)],
        round: &Round,
        visited: &Visited,
        ran: &Ran,
        gauge: &Arc<AtomicU64>,
        (layer, landing): (&mut Vec<Arc<Piece>>, &mut Vec<Arc<Piece>>),
    ) -> Option<String> {
        round.pause.store(false, Relaxed);
        let task = Task { job, target, round, visited, depth: ran.depth, gauge };
        let mut add = |(steps, leaps): (Vec<Arc<Piece>>, Vec<Arc<Piece>>)| {
            layer.extend(steps);
            landing.extend(leaps);
        };
        let mut workers = std::mem::take(&mut self.workers);
        if round.left() == 1 {
            add(self.work(&task, &mut workers[0]));
            self.workers = workers;
            self.next_report = self.report(self.next_report, &task, ran);
            return None;
        }

        let threads = self.options.threads.clamp(1, round.left());
        let mut stop = None;
        let mut next_report = self.next_report;
        let search = &*self;
        std::thread::scope(|scope| {
            // Every worker holds a sender; the channel closes when the last one is done.
            let (sender, done) = channel::<()>();
            let handles: Vec<_> = workers[..threads]
                .iter_mut()
                .map(|worker| {
                    let (sender, task) = (sender.clone(), &task);
                    scope.spawn(move || {
                        let _sender = sender;
                        search.work(task, worker)
                    })
                })
                .collect();
            drop(sender);
            while done.recv_timeout(Duration::from_millis(50)) == Err(RecvTimeoutError::Timeout) {
                if stop.is_none() {
                    stop = search.over_limit(ran.expanded + round.expanded.load(Relaxed), visited, gauge);
                    if stop.is_some() {
                        round.pause.store(true, Relaxed);
                    }
                }

                search.limit_verdicts(false);
                next_report = search.report(next_report, &task, ran);
            }

            for h in handles {
                add(h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
            }
        });
        self.next_report = next_report;
        self.workers = workers;
        stop
    }

    /// Takes shares until the round is done or paused. Returns the new states of the
    /// next layer, and those leaps may have reached in the one after it.
    fn work(&self, task: &Task<'_>, w: &mut Worker) -> (Vec<Arc<Piece>>, Vec<Arc<Piece>>) {
        let Task { round, visited, gauge, .. } = *task;
        let mut steps = Sink { open: Vec::new(), done: Vec::new(), gauge };
        let mut leaps = Sink { open: Vec::new(), done: Vec::new(), gauge };
        // One state has at most a handful of successors, so it stays near BATCH.
        let mut pending: Vec<Pending> = Vec::with_capacity(BATCH * 2);
        let mut flush = |pending: &mut Vec<Pending>| {
            let mut new = 0;
            for p in pending.drain(..) {
                let entry = Entry::new(p.number, p.move_code, p.tag);
                if p.leap {
                    // Most of them are known already. The rest is stored in its turn.
                    if !visited.is_known_later(p.number, p.home) {
                        leaps.push(entry);
                    }
                } else if visited.insert(p.number, p.home) {
                    steps.push(entry);
                    new += 1;
                }
            }

            visited.len.fetch_add(new, Relaxed);
        };
        while !round.pause.load(Relaxed) {
            let i = round.next.fetch_add(1, Relaxed);
            let Some(share) = round.shares.get(i) else { break };
            let piece = share.piece.lock().expect("a live lock").take().expect("a piece is taken once");
            let mut generated = 0;
            for (j, &entry) in piece.entries.iter().enumerate() {
                if share.landing {
                    let (number, move_code, tag) = (entry.number(), entry.move_code(), entry.tag);
                    pending.push(Pending { number, home: visited.home(number), move_code, tag, leap: false });
                } else {
                    let tag = share.first_tag.map_or(entry.tag, |first| (first + j as u64) as u32);
                    if self.expand_state(task, w, entry, tag, &mut pending, &mut generated) {
                        *round.found.lock().expect("a live lock") = Some(tag);
                        round.pause.store(true, Relaxed);
                        break;
                    }
                }

                if pending.len() >= BATCH {
                    flush(&mut pending);
                }
            }

            flush(&mut pending);
            if !share.landing {
                round.expanded.fetch_add(piece.entries.len() as u64, Relaxed);
                round.generated.fetch_add(generated, Relaxed);
            }

            if visited.len() >= visited.grow_at || visited.needs_wide() || self.stuck.is_full() {
                round.pause.store(true, Relaxed);
            }
        }

        (steps.finish(), leaps.finish())
    }

    /// Adds the successors of one state to `pending`: those a step away, and those a turn
    /// and a step away. True if a step leads to the goal.
    ///
    /// The same tests in the same order as in A* (`solver/parallel.rs`,
    /// `expand_into_batch`), with the bound on top.
    #[inline]
    fn expand_state(
        &self,
        task: &Task<'_>,
        w: &mut Worker,
        entry: Entry,
        tag: u32,
        pending: &mut Vec<Pending>,
        generated: &mut u64,
    ) -> bool {
        let Task { job, target, round, visited, depth, .. } = *task;
        let mobile = &self.reduction.mobile_models;
        let number = entry.number();
        self.load(w, number);
        let parent_verdict = self.stuck_on.then(|| self.stuck.layout_verdict(&w.room, &w.wide, &mut w.probe));
        let reversal = if self.options.skip_reversals { reversal_of(entry.move_code()) } else { -1 };
        let mut undo = Undo::Nothing;
        for (s, &symbol) in self.symbols.iter().enumerate() {
            // Left and right first turn a fish that faces the other way.
            let leap = match (s % 4, self.fish[s]) {
                (2, Some((slot, _))) => !w.undo[slot].is_left,
                (3, Some((slot, _))) => w.undo[slot].is_left,
                _ => false,
            };
            // Moves left after it, to solve the level and to reach the goal.
            let moves = 1 + i32::from(leap);
            let solved_within = job.solved_within - (depth + moves);
            let within = job.bound - (depth + moves);
            if within < 0 || s as i32 == reversal {
                continue;
            }

            match undo {
                Undo::Nothing => {}
                Undo::Fish(slot) => w.room.restore_fish_from(&w.undo, mobile, slot),
                Undo::Mobile => w.room.restore_mobile_from(&w.undo, mobile),
            }

            undo = Undo::Mobile;
            if leap {
                if !w.room.apply_move(symbol) {
                    // The fish is gone.
                    continue;
                }

                assert!(w.room.last_move_was_turn(), "layer search: a turn did more than turn a fish");
            }

            if !w.room.apply_move(symbol) {
                continue;
            }

            let fast = w.room.last_move_was_fast();
            let fish = if fast { self.fish[s] } else { None };
            if let Some((slot, _)) = fish {
                undo = Undo::Fish(slot);
            }

            if let Err(message) = self.reduction.throw_if_frozen_moved(&w.room) {
                panic!("{message}");
            }

            *generated += 1;
            if w.room.is_solved() {
                if matches!(job.goal, Goal::Solved) {
                    if !leap {
                        return true;
                    }

                    *round.leapt.lock().expect("a live lock") = Some(tag);
                }

                continue;
            }

            let Some(h) = self.estimate(&w.room) else { continue };
            if h > solved_within {
                continue;
            }

            if let Some(parent) = &parent_verdict
                && h > 0
            {
                let own;
                let verdict: &Verdict = if fast {
                    parent
                } else {
                    w.room.write_state_key_for(&mut w.child_wide, mobile);
                    own = self.stuck.layout_verdict(&w.room, &w.child_wide, &mut w.probe);
                    &own
                };
                let raised = self.stuck.evaluate(verdict, &w.room, h, self.options.stuck_distances);
                if raised != h {
                    self.stuck_effects.fetch_add(1, Relaxed);
                }

                if raised < 0 || raised > solved_within {
                    continue;
                }
            }

            // One symbol moves one fish, so their distances to the target add up.
            let to_target: i64 = target
                .iter()
                .map(|(model, distance)| {
                    let m = w.room.state(*model);
                    i64::from(distance.at(i32::from(m.x), i32::from(m.y), m.is_left))
                })
                .sum();
            if to_target > i64::from(within) {
                continue;
            }

            let next = match fish {
                // A fast move changes the moving fish alone (solver/docs/046).
                Some((slot, f)) => self.numbers.step(number, f, &w.undo[slot], w.room.state(mobile[slot])),
                None => self.numbers.encode(w.room.models(), &mut w.scratch),
            };
            self.assert_one_step(w);
            if let Goal::State(goal) = job.goal
                && within == 0
            {
                // In the last layer only the goal itself counts.
                if next == goal {
                    if !leap {
                        return true;
                    }

                    *round.leapt.lock().expect("a live lock") = Some(tag);
                }

                continue;
            }

            let home = visited.home(next);
            pending.push(Pending { number: next, home, move_code: move_code(s, &w.room), tag, leap });
        }

        false
    }

    /// Two ways to one state differ in length by an even number, and by an odd one if
    /// the states differ by one turn. That is why an older state is enough, whichever
    /// way its fish face (solver/docs/051), and it holds only if every step moves one
    /// fish by one cell. Once a fish is gone, it is no longer needed.
    #[inline]
    fn assert_one_step(&self, w: &Worker) {
        let mut cells = 0;
        for (slot, _) in self.fish.iter().step_by(4).flatten() {
            let (before, after) = (&w.undo[*slot], w.room.state(self.reduction.mobile_models[*slot]));
            if after.is_lost {
                return;
            }

            cells += (before.x - after.x).abs() + (before.y - after.y).abs();
        }

        assert!(cells == 1, "layer search: a step moved the fish by {cells} cells");
    }

    /// Moves needed at least from an unsolved room; `None` if it is lost.
    #[inline]
    fn estimate(&self, room: &Room) -> Option<i32> {
        if !room.is_solvable() || room.cannot_move() {
            return None;
        }

        Some(self.heuristic.estimate(room)).filter(|&h| h < RelaxedDistance::UNREACHABLE)
    }

    /// Puts a state into the worker's room and undo buffer.
    #[inline]
    fn load(&self, w: &mut Worker, number: u64) {
        self.numbers.decode(number, &mut w.wide, &mut w.layout);
        w.room.restore_mobile(&w.wide, &self.reduction.mobile_models);
        w.room.save_mobile(&mut w.undo, &self.reduction.mobile_models);
    }

    /// For every fish inside the room in `state`, its walls-only distances to there.
    fn distances_to(&mut self, state: u64) -> Vec<(usize, RelaxedDistance)> {
        let mut w = self.workers.pop().unwrap_or_else(|| self.new_worker());
        self.load(&mut w, state);
        let mut distances = Vec::new();
        for unit in self.level.units.iter() {
            let m = w.room.state(unit.model);
            let (x, y) = (i32::from(m.x), i32::from(m.y));
            let inside = (0..self.level.width).contains(&x) && (0..self.level.height).contains(&y);
            if inside && m.is_alive && !m.is_out {
                let walls = &self.reduction.walls;
                distances.push((unit.model, RelaxedDistance::to_cell(self.level, unit.model, walls, x, y, m.is_left)));
            }
        }

        self.workers.push(w);
        distances
    }

    fn new_worker(&self) -> Worker {
        // The level already built a room once (`solve`), so this cannot fail.
        let mut room = Room::new(Arc::clone(self.level)).expect("a room for a worker");
        room.set_record_touches(false);
        let wide = vec![0; self.reduction.state_key_size()];
        Worker {
            room,
            child_wide: wide.clone(),
            wide,
            layout: None,
            undo: vec![ModelState::default(); self.reduction.mobile_models.len()],
            probe: self.stuck.new_probe(),
            scratch: Vec::new(),
        }
    }

    /// Moves the states into a larger main table, made for the item layouts to be
    /// expected once it is full.
    fn grow(&self, visited: &mut Visited, cap: &mut u64) {
        let old = visited.main().bytes();
        let mut main = old.saturating_mul(GROWTH).min(*cap);
        if let Some(lease) = &self.lease {
            main = main.min((lease.room() as f64 * 0.9) as u64);
        }

        // Layouts grow no faster than states do, and a state takes two bytes or more.
        let more = (main as f64 / 2.0 / visited.len() as f64).max(1.0);
        let layouts = (self.numbers.layouts() as f64 * more) as u64 + FIRST_LAYOUTS;
        let space = self.numbers.space();
        let wanted = layouts.saturating_mul(self.numbers.fish_space()).min(space);
        let new = if main < old / 2 * 3 {
            None
        } else {
            let main_space = Visited::main_space_for(wanted, space, main);
            let wide = if main >= 64 << 20 { main / 16 } else { 0 };
            Visited::new(main_space, space, main, wide, self.numbers.facing_bits())
        };
        let Some(mut new) = new else {
            // No room. The wide tables take what no longer fits.
            *cap = old;
            return;
        };
        new.take_over(visited, self.options.threads.max(1));
        *visited = new;
    }

    /// Sets how much the stuck-item rule may remember, by the memory left now.
    fn limit_verdicts(&self, least: bool) {
        let room = self.lease.as_ref().filter(|_| !least).map_or(0, Lease::room);
        let share = room.saturating_add(self.stuck.cached_bytes()) / VERDICTS_SHARE;
        self.stuck.set_cache_limit(if least { CACHE_BYTE_LIMIT } else { share.clamp(CACHE_BYTE_LIMIT, MOST_VERDICTS) });
    }

    fn bytes(&self, visited: &Visited, gauge: &AtomicU64) -> u64 {
        visited.bytes() + gauge.load(Relaxed) + self.numbers.memory_bytes()
    }

    /// Why to stop now, if so. A solution once found is rebuilt whatever the time
    /// and the number of states.
    fn over_limit(&self, expanded: u64, visited: &Visited, gauge: &AtomicU64) -> Option<String> {
        if !self.rebuilding {
            if expanded >= self.options.max_nodes.max(0) as u64 {
                return Some("node limit reached".into());
            }

            if self.options.time_limit.is_some_and(|limit| self.started.elapsed() > limit) {
                return Some("time limit reached".into());
            }
        }

        let why = self.lease.as_ref()?.should_stop(self.bytes(visited, gauge) as i64)?;
        Some(format!("memory limit reached ({why})"))
    }

    /// Prints a progress line if it is due; returns when the next one is.
    fn report(&self, due: f64, task: &Task<'_>, ran: &Ran) -> f64 {
        let Some(progress) = &self.options.progress else { return due };
        let elapsed = self.started.elapsed().as_secs_f64();
        if elapsed < due {
            return due;
        }

        let expanded = ran.expanded + task.round.expanded.load(Relaxed);
        let mut line = format!(
            "  {elapsed:>6.0}s  {} {:>3}/{:<3}  expanded {:>13}  stored {:>13}  {:>6.0} MB",
            if self.rebuilding { "path" } else { "move" },
            ran.depth + 1,
            task.job.bound,
            group(expanded as i64),
            group(task.visited.len() as i64),
            self.bytes(task.visited, task.gauge) as f64 / (1024.0 * 1024.0),
        );
        if let Some(lease) = &self.lease {
            line.push_str(&format!("  free {}", MemoryGuard::gb(lease.guard().last_available())));
        }

        progress(&line);
        elapsed + self.options.progress_seconds
    }
}

/// When the main table should next grow; never if it may not.
/// The size of the next wide table: as planned, or what is left of the `room` once the
/// layers, now of `layers` bytes, may grow by a quarter. `None` if that is too little.
fn wide_bytes(planned: u64, room: u64, layers: u64) -> Option<u64> {
    let spare = room.saturating_sub(layers / 4);
    if planned <= spare { Some(planned) } else { (spare >= SMALLEST_WIDE).then_some(spare) }
}

fn set_growth(visited: &mut Visited, cap: u64) {
    let main = visited.main();
    visited.grow_at = if main.bytes() < cap { (main.slots() as f64 * CROWDED) as u64 } else { u64::MAX };
}

#[cfg(test)]
mod tests {
    use super::{SMALLEST_WIDE, wide_bytes};

    #[test]
    fn a_wide_table_shrinks_to_the_room_left() {
        const MB: u64 = 1 << 20;
        assert_eq!(wide_bytes(992 * MB, u64::MAX, 0), Some(992 * MB));
        assert_eq!(wide_bytes(992 * MB, 1100 * MB, 400 * MB), Some(992 * MB));
        // hanoi within 402 moves stopped here, some MB short of a full one.
        assert_eq!(wide_bytes(992 * MB, 990 * MB, 400 * MB), Some(890 * MB));
        assert_eq!(wide_bytes(992 * MB, 100 * MB, 400 * MB), None);
        assert_eq!(wide_bytes(992 * MB, 0, 0), None);
        // A small search needs only a small one.
        assert_eq!(wide_bytes(MB, MB, 0), Some(MB));
        assert_eq!(wide_bytes(2 * SMALLEST_WIDE, SMALLEST_WIDE, 0), Some(SMALLEST_WIDE));
    }
}
