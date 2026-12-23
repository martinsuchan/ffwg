//! Makes a known solution shorter.
//!
//! The solution is cut into windows, and for each window A* looks for a shorter way between its
//! two end states. Windows grow until a search takes too many states. A window with no shorter
//! way is remembered, also across later changes of the solution. Many windows are searched at
//! once, one per thread, and gains that do not overlap are put in together.
//!
//! Searches come in several modes. The full one proves a window optimal. The others keep to the
//! plan of the known solution (only the critters that moved in the window, only item layouts near
//! those on the path) and so reach over much longer windows.
//!
//! Between the passes, moves of different critters are shuffled where that changes nothing. It
//! costs no moves, and gives the next pass other windows.
//!
//! What was searched can be kept in a file (`remember`), so that the next run does not search the
//! same windows again: those with no shorter way, and those a search of so many states could not
//! finish. A window is known by its first and last state and its length. Windows of the modes that
//! keep to the plan also by the states in between, since the plan is what they search.

use crate::codec::{Codec, hash_bytes, mix};
use crate::estimate::{Estimate, Fields};
use crate::level::Dir;
use crate::memory::MemoryGuard;
use crate::near::Near;
use crate::physics::{Outcome, Room, Rules, State};
use crate::search::{Aim, End, Finish, MOST_MOVES, Options, Reach, Rejoin, Search};
use crate::solution::Move;
use rayon::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::Path as FilePath;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Mode {
    /// Move only the critters that the known solution moves in the window.
    pub same_critters: bool,
    /// Keep the items within so many changes of the known path.
    pub near: Option<u8>,
    /// Quarters of the guide, as in `Options`: above 4 for some shorter way instead of the
    /// shortest one.
    pub weight: u32,
}

pub const FULL: Mode = Mode {
    same_critters: false,
    near: None,
    weight: 4,
};

impl Mode {
    /// Does a window of this mode depend on the states in between, not only on its ends?
    fn keeps_to_plan(self) -> bool {
        self.same_critters || self.near.is_some()
    }

    fn text(self) -> String {
        let near = self.near.map_or("-".into(), |d| d.to_string());
        format!("c{}n{near}w{}", self.same_critters as u8, self.weight)
    }

    fn parse(text: &str) -> Option<Mode> {
        let (c, rest) = text.strip_prefix('c')?.split_once('n')?;
        let (near, weight) = rest.split_once('w')?;
        Some(Mode {
            same_critters: c == "1",
            near: if near == "-" {
                None
            } else {
                Some(near.parse().ok()?)
            },
            weight: weight.parse().ok()?,
        })
    }
}

/// Raise when the rules or the bounds change in a way the fingerprint of a room may miss: the
/// files of windows searched before are then made anew.
const WINDOWS_VERSION: u64 = 3;

/// A window by its first state: the last state, the length and, for a mode that keeps to the plan,
/// the hash of all states (`Path::span`); 0 otherwise.
type Far = (u64, u32, u64);

/// A stretch of the path: its first and last state and its length.
type Stretch = (u64, u64, usize);

#[derive(Clone)]
pub struct Path {
    pub moves: Vec<Move>,
    /// The state before each move.
    states: Vec<State>,
    /// Hash of each state, and 0 for the end.
    keys: Vec<u64>,
    /// `prefix[i]`: hash of the keys before `i`, to give the hash of any span at once.
    prefix: Vec<u64>,
    /// Stars not collected at the end.
    pub last_stars: u64,
}

impl Path {
    pub fn len(&self) -> usize {
        self.moves.len()
    }

    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    /// Hash of the keys of the states `from..=to`.
    fn span(&self, from: usize, to: usize) -> u64 {
        let mut power = 1u64;
        let mut base = SPAN_BASE;
        let mut n = to + 1 - from;
        while n > 0 {
            if n & 1 != 0 {
                power = power.wrapping_mul(base);
            }
            base = base.wrapping_mul(base);
            n >>= 1;
        }
        mix(self.prefix[to + 1].wrapping_sub(self.prefix[from].wrapping_mul(power))) | 1
    }

    /// The window `from..to` as `Far`.
    fn far(&self, from: usize, to: usize, mode: Mode) -> Far {
        let span = if mode.keeps_to_plan() {
            self.span(from, to)
        } else {
            0
        };
        (self.keys[to], (to - from) as u32, span)
    }
}

const SPAN_BASE: u64 = 0x9e37_79b9_7f4a_7c15;

/// See `Improver::straighten`.
const FULL_IN_A_ROW: usize = 3;

struct Gain {
    from: usize,
    to: usize,
    moves: Vec<Move>,
}

impl Gain {
    fn saved(&self) -> usize {
        self.to - self.from - self.moves.len()
    }
}

#[derive(Debug)]
enum Window {
    Shorter(Vec<Move>),
    Proven,
    /// The search stopped. True if it took all the states it was given.
    Unknown(bool),
}

pub struct Improver<'a> {
    /// Tells rooms apart in what threads keep.
    id: u64,
    rules: &'a Rules,
    codec: &'a Codec<'a>,
    finish: Estimate<'a>,
    all_stars: bool,
    pub guard: Option<&'a MemoryGuard>,
    pub deadline: Option<Instant>,
    /// With it, `improve` stops after so long without a gain, and at the latest at the second one.
    patience: Option<(Duration, Option<Instant>)>,
    /// Windows known to have no shorter way, by mode and the hash of the first state.
    proven: HashMap<(Mode, u64), Vec<Far>>,
    /// Windows where a search took all the states it was given, and the most it was given.
    stopped: HashMap<(Mode, u64, Far), usize>,
    /// Where `straighten` found nothing: the first and last state and the length, with the most
    /// states given, and whether all were taken. Strictly it depends on the rest of the path too,
    /// but a room where nothing is found any more would be searched the same way again and again.
    /// For the same reason it is not kept in the file: the next run tries everything once more.
    no_detour: HashMap<Stretch, (usize, bool)>,
    /// Usual length of a window that can be searched, by mode and budget.
    usual: HashMap<(Mode, usize), usize>,
    seed: u64,
    /// Where what is searched is written down, and what waits to be.
    file: Option<File>,
    unwritten: Vec<String>,
}

impl<'a> Improver<'a> {
    /// With `all_stars`, only solutions collecting every star count.
    pub fn new(rules: &'a Rules, codec: &'a Codec<'a>, all_stars: bool) -> Improver<'a> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Improver {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            rules,
            codec,
            finish: Estimate::new(rules, codec, all_stars),
            all_stars,
            guard: None,
            deadline: None,
            patience: None,
            proven: HashMap::new(),
            stopped: HashMap::new(),
            no_detour: HashMap::new(),
            usual: HashMap::new(),
            seed: 1,
            file: None,
            unwritten: Vec::new(),
        }
    }

    /// Reads the windows searched before from this file, and writes the new ones to it. A file
    /// made for other rules, bounds or another room is begun anew, and so it is with `forget`.
    /// Says what was read.
    pub fn remember(&mut self, path: &FilePath, forget: bool) -> Result<String, String> {
        let head = format!(
            "ff2solve windows {WINDOWS_VERSION} {:016x}",
            self.fingerprint()
        );
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let (mut proven, mut stopped) = (0, 0);
        let said = match text.lines().next() {
            Some(first) if first == head && !forget => {
                for line in text.lines().skip(1) {
                    match self.read_line(line) {
                        Some('P') => proven += 1,
                        Some('S') => stopped += 1,
                        _ => {}
                    }
                }
                format!("{proven} windows with no shorter way, {stopped} too large")
            }
            Some(_) if !forget => "rules, bounds or room changed: begun anew".into(),
            _ => "none known".into(),
        };
        if text.lines().next() != Some(head.as_str()) || forget {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(err)?;
            }
            std::fs::write(path, head + "\n").map_err(err)?;
        }
        let file = File::options().append(true).open(path).map_err(err)?;
        self.file = Some(file);
        Ok(said)
    }

    /// Takes one line of a file of windows; returns its kind if it is fine.
    fn read_line(&mut self, line: &str) -> Option<char> {
        let words: Vec<&str> = line.split(' ').collect();
        let hex = |i: usize| u64::from_str_radix(words.get(i)?, 16).ok();
        let number = |i: usize| words.get(i)?.parse::<usize>().ok();
        let kind = words.first()?.chars().next()?;
        let mode = Mode::parse(words.get(1)?)?;
        match (kind, words.len()) {
            ('P' | 'S', _) => {
                let (from, far) = (hex(2)?, (hex(3)?, number(4)? as u32, hex(5)?));
                if kind == 'P' {
                    self.proven.entry((mode, from)).or_default().push(far);
                } else {
                    let most = self.stopped.entry((mode, from, far)).or_default();
                    *most = (*most).max(number(6)?);
                }
            }
            ('L', 4) => {
                self.usual.insert((mode, number(2)?), number(3)?);
            }
            _ => return None,
        }
        Some(kind)
    }

    /// Writes down the lines waiting.
    fn write(&mut self) {
        if let Some(file) = &mut self.file
            && !self.unwritten.is_empty()
        {
            let text = self.unwritten.concat();
            if let Err(e) = file.write_all(text.as_bytes()) {
                eprintln!("{}: windows not written: {e}", self.rules.level.name);
                self.file = None;
            }
        }
        self.unwritten.clear();
    }

    /// Notes a window with no shorter way.
    fn note_proven(&mut self, mode: Mode, from: u64, far: Far) {
        let list = self.proven.entry((mode, from)).or_default();
        if !list.contains(&far) {
            list.push(far);
            let (to, len, span) = far;
            let m = mode.text();
            (self.unwritten).push(format!("P {m} {from:x} {to:x} {len} {span:x}\n"));
        }
    }

    /// Notes a window too large for a search of `budget` states.
    fn note_stopped(&mut self, mode: Mode, from: u64, far: Far, budget: usize) {
        let most = self.stopped.entry((mode, from, far)).or_default();
        if *most < budget {
            *most = budget;
            let (to, len, span) = far;
            let m = mode.text();
            (self.unwritten).push(format!("S {m} {from:x} {to:x} {len} {span:x} {budget}\n"));
        }
    }

    /// What the windows depend on: the room, the rules and the bounds, as far as a fixed random
    /// walk through the room shows them.
    fn fingerprint(&self) -> u64 {
        let rules = self.rules;
        let mut h =
            mix(WINDOWS_VERSION ^ (self.all_stars as u64) << 8 ^ (rules.uncounted as u64) << 9);
        h = mix(h ^ hash_bytes(format!("{:?}", rules.level).as_bytes()));
        let back = Estimate::toward(rules, self.codec, &mut Fields::default(), &rules.start);
        let mut room = Room::new(rules);
        let mut bytes = Vec::new();
        let mut seed = 0x5eed_u64;
        for _ in 0..2000 {
            seed = seed.wrapping_add(SPAN_BASE);
            let r = mix(seed);
            let critter = (r % rules.critters as u64) as usize;
            let outcome = room.step(critter, Dir::ALL[(r >> 32) as usize % 4]);
            let s = &room.state;
            h = mix(h ^ outcome as u64 ^ self.key(s, &mut bytes));
            let finish = self.finish.of(s, self.finish.tag(s)) as u64;
            h = mix(h ^ finish ^ (back.of(s, back.tag(s)) as u64) << 32);
            if outcome == Outcome::Rest {
                room.commit();
            } else {
                room.undo();
            }
        }
        h
    }

    /// Stop after `idle` without a gain. A deadline set before stays the latest end.
    pub fn stop_when_idle(&mut self, idle: Duration) {
        self.patience = Some((idle, self.deadline));
        self.gained();
    }

    /// A shorter solution was found, so the time without a gain begins anew.
    fn gained(&mut self) {
        if let Some((idle, last)) = self.patience {
            let end = Instant::now() + idle;
            self.deadline = Some(last.map_or(end, |l| l.min(end)));
        }
    }

    pub fn late(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }

    fn key(&self, s: &State, bytes: &mut Vec<u8>) -> u64 {
        // The numbers of odd cells differ from run to run, their contents do not.
        let odd = (s.odd.iter()).fold(0, |h, &(c, v)| mix(h ^ (c as u64) << 8 ^ v as u64));
        self.codec.layout(s, bytes);
        bytes.truncate(bytes.len() - crate::codec::ODD_BYTES);
        let c = self.codec.critters(s);
        mix(odd ^ hash_bytes(bytes) ^ mix(c as u64) ^ mix((c >> 64) as u64 ^ 0x5bd1)) | 1
    }

    /// Replays a solution and cuts out the loops.
    pub fn path(&self, moves: &[Move]) -> Result<Path, String> {
        let mut moves = moves.to_vec();
        loop {
            let path = self.replay(&moves)?;
            let mut last = HashMap::new();
            for (i, k) in path.keys.iter().enumerate() {
                last.insert(*k, i);
            }
            let mut loops = Vec::new();
            let mut i = 0;
            while i < path.len() {
                let to = last[&path.keys[i]];
                if to > i {
                    loops.push(Gain {
                        from: i,
                        to,
                        moves: Vec::new(),
                    });
                }
                i = to + 1;
            }
            if loops.is_empty() {
                return Ok(path);
            }
            moves = self.splice(&path, &loops)?;
        }
    }

    fn replay(&self, moves: &[Move]) -> Result<Path, String> {
        let mut room = Room::new(self.rules);
        room.looks = self.rules.start_looks;
        let mut path = Path {
            moves: Vec::new(),
            states: Vec::new(),
            keys: Vec::new(),
            prefix: Vec::new(),
            last_stars: 0,
        };
        let mut bytes = Vec::new();
        for (i, &(c, d)) in moves.iter().enumerate() {
            path.states.push(room.state.clone());
            path.keys.push(self.key(&room.state, &mut bytes));
            path.moves.push((c, d));
            let outcome = room.play(c as usize, d);
            match outcome {
                Outcome::Rest => room.commit(),
                Outcome::Solved => {
                    path.last_stars = room.state.stars;
                    path.keys.push(0);
                    if self.all_stars && path.last_stars != 0 {
                        return Err("not all stars".into());
                    }
                    path.prefix = vec![0];
                    for &k in &path.keys {
                        let last = *path.prefix.last().unwrap();
                        path.prefix
                            .push(last.wrapping_mul(SPAN_BASE).wrapping_add(k));
                    }
                    return Ok(path);
                }
                _ => return Err(format!("move {} of {}: {outcome:?}", i + 1, moves.len())),
            }
        }
        Err("not solved at the end".into())
    }

    /// For each critter of `old` the number of the equal one that stands in its place in `new`.
    fn stand_ins(&self, old: &State, new: &State) -> Option<Vec<u8>> {
        let place =
            |s: &State, k: usize| (s.placed >> k & 1 != 0).then(|| (s.pos[k], s.stick[k] as u8));
        let mut used = 0u32;
        (0..self.rules.critters)
            .map(|c| {
                let found = (self.codec.equal_to(c))
                    .filter(|&k| used >> k & 1 == 0)
                    .find(|&k| place(new, k) == place(old, c))?;
                used |= 1 << found;
                Some(found as u8)
            })
            .collect()
    }

    /// Plays the moves of the path from `at` on from state `s`, where the critters stand as in
    /// the path. If that solves the room, returns the stars left.
    fn play_tail(&self, path: &Path, at: usize, s: &State, room: &mut Room) -> Option<u64> {
        let map = self.stand_ins(&path.states[at], s)?;
        room.load(s);
        for &(c, d) in &path.moves[at..] {
            match room.step(map[c as usize] as usize, d) {
                Outcome::Rest => room.commit(),
                Outcome::Solved => return Some(room.state.stars),
                _ => return None,
            }
        }
        None
    }

    /// Puts other moves into some windows. Where that swaps equal critters, the moves after it
    /// are given to the critter that now stands in the old one's place.
    fn splice(&self, path: &Path, gains: &[Gain]) -> Result<Vec<Move>, String> {
        let mut room = Room::new(self.rules);
        room.looks = self.rules.start_looks;
        let mut map: Vec<u8> = (0..self.rules.critters as u8).collect();
        let mut out = Vec::new();
        let mut play = |m: &[Move], map: &[u8], room: &mut Room| {
            for &(c, d) in m {
                let c = map[c as usize];
                out.push((c, d));
                match room.play(c as usize, d) {
                    Outcome::Rest => room.commit(),
                    Outcome::Solved => {}
                    o => return Err(format!("spliced move {}: {o:?}", out.len())),
                }
            }
            Ok(())
        };
        let mut at = 0;
        for g in gains {
            play(&path.moves[at..g.from], &map, &mut room)?;
            play(&g.moves, &map, &mut room)?;
            at = g.to;
            if at == path.len() {
                break;
            }
            map = self
                .stand_ins(&path.states[at], &room.state)
                .ok_or("the windows do not fit together")?;
        }
        play(&path.moves[at..], &map, &mut room)?;
        Ok(out)
    }

    /// Distances that this thread keeps between searches in one room.
    fn with_fields<T>(&self, f: impl FnOnce(&mut Fields) -> T) -> T {
        thread_local! {
            static FIELDS: RefCell<(u64, Fields)> = RefCell::default();
        }
        FIELDS.with_borrow_mut(|(room, fields)| {
            if *room != self.id {
                (*room, *fields) = (self.id, Fields::default());
            }
            f(fields)
        })
    }

    /// Looks for a shorter way from state `from` to state `to` of the path.
    fn window(
        &self,
        path: &Path,
        from: usize,
        to: usize,
        mode: Mode,
        budget: usize,
        parallel: bool,
    ) -> Window {
        let near = mode.near.map(|depth| {
            let last = (to + 1).min(path.len());
            Near::new(self.codec, depth, &path.states[from..last])
        });
        let critters = if mode.same_critters {
            let moves = &path.moves[from..to];
            moves.iter().fold(0u8, |set, &(c, _)| set | 1 << c)
        } else {
            u8::MAX
        };
        let options = Options {
            guard: self.guard,
            max_moves: ((to - from) as u32 - 1).min(MOST_MOVES),
            max_states: budget,
            time: self
                .deadline
                .filter(|_| parallel)
                .map(|d| d.saturating_duration_since(Instant::now())),
            parallel,
            near: near.as_ref(),
            critters,
            weight: mode.weight,
            ..Options::default()
        };
        let run = |aim: &dyn Aim| {
            let report = Search::new(self.rules, self.codec, aim).run(&path.states[from], &options);
            match report.end {
                End::Found(moves) => Window::Shorter(moves),
                End::Exhausted => Window::Proven,
                End::Stopped(why) => Window::Unknown(why == "states"),
            }
        };
        if to == path.len() {
            return run(&Finish {
                estimate: &self.finish,
                all_stars: self.all_stars,
            });
        }
        let goal = &path.states[to];
        let estimate =
            self.with_fields(|fields| Estimate::toward(self.rules, self.codec, fields, goal));
        run(&Reach {
            estimate: &estimate,
            to: goal,
        })
    }

    /// For each index the end of the longest known window from there or before that has no
    /// shorter way.
    fn reach(&self, path: &Path, mode: Mode) -> Vec<usize> {
        let mut out = vec![0; path.len()];
        let mut far = 0;
        for i in 0..path.len() {
            for m in [mode, FULL] {
                for &(k, len, span) in self.proven.get(&(m, path.keys[i])).into_iter().flatten() {
                    let to = i + len as usize;
                    if to <= path.len() && path.far(i, to, m) == (k, len, span) {
                        far = far.max(to);
                    }
                }
            }
            out[i] = far;
        }
        out
    }

    /// Searches windows all along the path. Returns the path with all gains, if any.
    pub fn pass(&mut self, path: &Path, mode: Mode, budget: usize, parallel: bool) -> Option<Path> {
        let n = path.len();
        let reach = self.reach(path, mode);
        // Begin with what a smaller budget could do.
        let known = |((m, b), len): (&(Mode, usize), &usize)| (*m == mode).then_some((*b, *len));
        let usual = (self.usual.iter().filter_map(known))
            .filter(|(b, _)| *b <= budget)
            .max()
            .map_or(16, |(_, len)| len);
        let starts: Vec<usize> = (0..n).step_by((usual / 4).max(1)).collect();
        let one = |&from: &usize| -> (Vec<usize>, Vec<usize>, Option<Gain>) {
            let mut proven = Vec::new();
            let mut stopped = Vec::new();
            let mut len = usual;
            let mut tries = 0;
            let mut too_long = usize::MAX;
            while tries < 8 && !self.late() {
                let to = (from + len).min(n);
                let known = reach[from].max(proven.last().copied().unwrap_or(0));
                if to <= known {
                    if known == n || known + 1 >= from.saturating_add(too_long) {
                        break;
                    }
                    // Try a window well beyond the known ones.
                    len = (known - from) + (known - from).div_ceil(4).max(2);
                    len = len.min(too_long - 1);
                    if from + len <= known {
                        break;
                    }
                    continue;
                }
                tries += 1;
                // Too large for this many states before.
                let key = (mode, path.keys[from], path.far(from, to, mode));
                let window = match self.stopped.get(&key) {
                    Some(&most) if most >= budget => Window::Unknown(false),
                    _ => self.window(path, from, to, mode, budget, parallel),
                };
                match window {
                    Window::Shorter(moves) => {
                        return (proven, stopped, Some(Gain { from, to, moves }));
                    }
                    Window::Proven => {
                        proven.push(to);
                        if to == n {
                            break;
                        }
                        len = (len + len.div_ceil(2)).min(too_long - 1);
                        if from + len <= to {
                            break;
                        }
                    }
                    Window::Unknown(full) => {
                        if full {
                            stopped.push(to);
                        }
                        too_long = len;
                        if !proven.is_empty() || len <= 4 {
                            break;
                        }
                        len = len * 5 / 8;
                    }
                }
            }
            (proven, stopped, None)
        };
        let results: Vec<_> = if parallel {
            starts.iter().map(one).collect()
        } else {
            starts.par_iter().with_max_len(1).map(one).collect()
        };

        let mut gains = Vec::new();
        let (mut total, mut count) = (0, 0);
        for (&from, (proven, stopped, gain)) in starts.iter().zip(results) {
            if let Some(&to) = proven.last() {
                total += to - from;
                count += 1;
                self.note_proven(mode, path.keys[from], path.far(from, to, mode));
            }
            for to in stopped {
                let far = path.far(from, to, mode);
                self.note_stopped(mode, path.keys[from], far, budget);
            }
            gains.extend(gain);
        }
        if let Some(usual) = total.checked_div(count) {
            let usual = usual.clamp(8, 400);
            if self.usual.insert((mode, budget), usual) != Some(usual) {
                (self.unwritten).push(format!("L {} {budget} {usual}\n", mode.text()));
            }
        }
        if gains.is_empty() {
            self.write();
            return None;
        }
        let gains = best_together(gains, n);
        let out = match self.splice(path, &gains).and_then(|m| self.path(&m)) {
            Ok(p) => {
                assert!(p.len() < n);
                Some(p)
            }
            Err(e) => {
                eprintln!("{}: {e}", self.rules.level.name);
                // At least the gains one by one, the best first.
                let mut sorted: Vec<&Gain> = gains.iter().collect();
                sorted.sort_by_key(|g| g.moves.len() as isize - (g.to - g.from) as isize);
                (sorted.into_iter()).find_map(|g| {
                    self.path(&self.splice(path, std::slice::from_ref(g)).ok()?)
                        .ok()
                })
            }
        };
        // A gain of the full search is a shortest way; the others are shortest within their plan.
        if let Some(p) = &out
            && mode.weight == 4
        {
            let mut at = HashMap::new();
            for (i, k) in p.keys.iter().enumerate() {
                at.entry(*k).or_insert(i);
            }
            for g in &gains {
                if let (Some(&from), Some(&to)) =
                    (at.get(&path.keys[g.from]), at.get(&path.keys[g.to]))
                    && to >= from
                    && to - from == g.moves.len()
                {
                    self.note_proven(mode, p.keys[from], p.far(from, to, mode));
                }
            }
        }
        self.write();
        out
    }

    /// Looks for ways of at most `most` moves from state `from` after which the critters stand as
    /// in state `to` and the rest of the path still works. The items may end up elsewhere.
    /// Without one, says whether the search took all the states it was given.
    fn rejoin(
        &self,
        path: &Path,
        (from, to): (usize, usize),
        most: usize,
        budget: usize,
        seed: u64,
        avoid: Option<&[u8]>,
    ) -> Result<Vec<Move>, bool> {
        let (start, goal) = (&path.states[from], &path.states[to]);
        let room = Mutex::new(Room::new(self.rules));
        let tries = AtomicUsize::new(0);
        let works = |s: &State| {
            tries.fetch_add(1, Ordering::Relaxed) < 300
                && (self.play_tail(path, to, s, &mut room.lock().unwrap()))
                    .is_some_and(|left| !self.all_stars || left == 0)
        };
        if self.codec.critters(start) == self.codec.critters(goal) && works(start) {
            return Ok(Vec::new());
        }
        let estimate = self
            .with_fields(|fields| Estimate::critters_toward(self.rules, self.codec, fields, goal));
        let aim = Rejoin {
            estimate: &estimate,
            to: goal,
            works: &works,
        };
        let options = Options {
            max_moves: (most as u32).min(MOST_MOVES),
            max_states: budget,
            parallel: false,
            seed,
            avoid,
            ..Options::default()
        };
        match Search::new(self.rules, self.codec, &aim)
            .run(start, &options)
            .end
        {
            End::Found(moves) => Ok(moves),
            End::Stopped(why) => Err(why == "states"),
            End::Exhausted => Err(false),
        }
    }

    /// Adds a detour that collects one more star, the cheapest one found. For paths that do not
    /// collect all; the improver must have been made without `all_stars`.
    pub fn add_star(&self, path: &Path, budget: usize) -> Option<Path> {
        let starts: Vec<usize> = (0..path.len()).step_by(path.len() / 200 + 1).collect();
        let left = path.last_stars;
        let best = Mutex::new(usize::MAX);
        let one = |&at: &usize| -> Option<Path> {
            let here = &path.states[at];
            let mut found = None;
            for star in crate::stuck::bits(left & here.stars) {
                let goal = State {
                    stars: here.stars & !(1 << star),
                    ..here.clone()
                };
                let room = Mutex::new(Room::new(self.rules));
                let tries = AtomicUsize::new(0);
                let works = |s: &State| {
                    s.stars >> star & 1 == 0
                        && tries.fetch_add(1, Ordering::Relaxed) < 1000
                        && (self.play_tail(path, at, s, &mut room.lock().unwrap()))
                            .is_some_and(|l| l.count_ones() < left.count_ones())
                };
                let estimate = self.with_fields(|fields| {
                    Estimate::critters_toward(self.rules, self.codec, fields, &goal)
                });
                let aim = Rejoin {
                    estimate: &estimate,
                    to: &goal,
                    works: &works,
                };
                let options = Options {
                    max_moves: (*best.lock().unwrap() - 1).min(1000) as u32,
                    max_states: budget,
                    parallel: false,
                    ..Options::default()
                };
                let search = Search::new(self.rules, self.codec, &aim);
                if let End::Found(moves) = search.run(here, &options).end {
                    let mut best = best.lock().unwrap();
                    if moves.len() < *best {
                        *best = moves.len().max(1);
                        let gain = Gain {
                            from: at,
                            to: at,
                            moves,
                        };
                        found = self.splice(path, &[gain]).and_then(|m| self.path(&m)).ok();
                    }
                }
            }
            found
        };
        let found = starts.par_iter().with_max_len(1).filter_map(one);
        found
            .filter(|p| p.last_stars.count_ones() < left.count_ones())
            .min_by_key(Path::len)
    }

    /// Looks for a solution with all stars that keeps the items near a path that misses some,
    /// farther and farther from it, as long as one search takes no more than `budget` states.
    pub fn with_all_stars(&self, path: &Path, weight: u32, budget: usize) -> Option<Path> {
        let finish = Estimate::new(self.rules, self.codec, true);
        let aim = Finish {
            estimate: &finish,
            all_stars: true,
        };
        for depth in 0..100 {
            if self.late() {
                break;
            }
            let near = Near::new(self.codec, depth, &path.states);
            let options = Options {
                guard: self.guard,
                max_states: budget,
                time: (self.deadline).map(|d| d.saturating_duration_since(Instant::now())),
                weight,
                near: Some(&near),
                ..Options::default()
            };
            let search = Search::new(self.rules, self.codec, &aim);
            let report = search.run(&path.states[0], &options);
            match report.end {
                End::Found(moves) => return self.path(&moves).ok(),
                End::Exhausted => {}
                End::Stopped(_) => break,
            }
        }
        None
    }

    /// Tries to leave out detours all along the path: pushes nobody needs later, and the like.
    /// Once `FULL_IN_A_ROW` searches from a place took all their states, the longer ways from
    /// there are left alone: they cost most of the time and hardly ever bring anything. Nor is
    /// a stretch searched again that held nothing before, unless with more states.
    pub fn straighten(&mut self, path: &Path, budget: usize) -> Option<Path> {
        let n = path.len();
        let step = (n / 400).max(1);
        let first = self.random(step);
        let shortest = 2 + self.random(3);
        let starts: Vec<usize> = (first..n - 1).step_by(step).collect();
        let one = |&from: &usize| -> (Option<Gain>, Vec<(Stretch, bool)>) {
            let mut best: Option<Gain> = None;
            let mut nothing = Vec::new();
            let mut len = shortest;
            let mut full_in_a_row = 0;
            while from + len < n && full_in_a_row < FULL_IN_A_ROW && !self.late() {
                let to = from + len;
                let stretch = (path.keys[from], path.keys[to], len);
                let found = match self.no_detour.get(&stretch) {
                    Some(&(most, full)) if most >= budget => Err(full),
                    _ => {
                        let found = self.rejoin(path, (from, to), len - 1, budget, 0, None);
                        if let Err(full) = found {
                            nothing.push((stretch, full));
                        }
                        found
                    }
                };
                match found {
                    Ok(moves) => {
                        full_in_a_row = 0;
                        if best.as_ref().is_none_or(|b| b.saved() < len - moves.len()) {
                            best = Some(Gain { from, to, moves });
                        }
                    }
                    Err(true) => full_in_a_row += 1,
                    Err(false) => {}
                }
                len += len.div_ceil(4);
            }
            (best, nothing)
        };
        let results: Vec<_> = starts.par_iter().with_max_len(1).map(one).collect();
        let mut gains = Vec::new();
        for (gain, nothing) in results {
            gains.extend(gain);
            for (stretch, full) in nothing {
                self.no_detour.insert(stretch, (budget, full));
            }
        }
        gains.sort_by_key(|g| std::cmp::Reverse(g.saved()));
        self.take_all(path, gains)
    }

    /// Puts in other ways from `rejoin`, as many as work together.
    fn take_all(&self, path: &Path, gains: Vec<Gain>) -> Option<Path> {
        // One may spoil another, so each is tried together with those taken before.
        let mut taken: Vec<Gain> = Vec::new();
        let mut best = None;
        for g in gains {
            let apart = |t: &Gain| g.to <= t.from || t.to <= g.from;
            if !taken.iter().all(apart) {
                continue;
            }
            let at = taken.partition_point(|t| t.from < g.from);
            taken.insert(at, g);
            match self.splice(path, &taken).and_then(|m| self.path(&m)) {
                Ok(p) => best = Some(p),
                Err(_) => {
                    taken.remove(at);
                }
            }
        }
        best
    }

    fn random(&mut self, below: usize) -> usize {
        self.seed = self.seed.wrapping_add(0x9e3779b97f4a7c15);
        (mix(self.seed) % below.max(1) as u64) as usize
    }

    /// Moves runs of one critter's moves to other times where the outcome stays the same.
    /// `grouping`: mostly so that critters change less often.
    pub fn shuffle(&mut self, path: &Path, tries: usize, grouping: bool) -> Path {
        let mut moves = path.moves.clone();
        let mut states = path.states.clone();
        let mut keys = path.keys.clone();
        let n = moves.len();
        let mut room = Room::new(self.rules);
        let mut bytes = Vec::new();
        for _ in 0..tries {
            let k = self.random(n);
            let c = moves[k].0;
            let (mut a, mut b) = (k, k + 1);
            while a > 0 && moves[a - 1].0 == c {
                a -= 1;
            }
            while b < n && moves[b].0 == c {
                b += 1;
            }
            if self.random(3) == 0 {
                a += self.random(b - a);
            }
            if self.random(3) == 0 {
                b -= self.random(b - a);
            }
            // The run a..b goes before or after some other moves.
            let far = 1 + self.random(40);
            let (lo, hi, cut) = if self.random(2) == 0 {
                (a.saturating_sub(far), b, a)
            } else {
                (a, (b + far).min(n), b)
            };
            if lo == cut || cut == hi || hi == n {
                continue;
            }
            let mut new: Vec<Move> = moves[cut..hi].to_vec();
            new.extend_from_slice(&moves[lo..cut]);
            if grouping && self.random(8) != 0 {
                let switches = |list: &[Move]| {
                    let before = (lo > 0).then(|| moves[lo - 1].0);
                    let all = before
                        .into_iter()
                        .chain(list.iter().map(|m| m.0))
                        .chain([moves[hi].0]);
                    let all: Vec<u8> = all.collect();
                    all.windows(2).filter(|w| w[0] != w[1]).count()
                };
                if switches(&new) > switches(&moves[lo..hi]) {
                    continue;
                }
            }
            room.load(&states[lo]);
            let mut passed = Vec::new();
            let fine = new.iter().all(|&(c, d)| {
                passed.push(room.state.clone());
                let rest = room.step(c as usize, d) == Outcome::Rest;
                if rest {
                    room.commit();
                }
                rest
            });
            // Equal critters must not be swapped, or the rest would not fit.
            if fine && room.state == states[hi] {
                for (i, s) in passed.into_iter().enumerate() {
                    keys[lo + i] = self.key(&s, &mut bytes);
                    states[lo + i] = s;
                }
                moves[lo..hi].copy_from_slice(&new);
            }
        }
        match self.path(&moves) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{}: shuffled: {e}", self.rules.level.name);
                path.clone()
            }
        }
    }

    /// Replaces parts of the path by other ways of the same length, or shorter if there are any.
    pub fn drift(&mut self, path: &Path, budget: usize) -> Path {
        let n = path.len();
        let mut windows = Vec::new();
        let mut at = self.random(20);
        while at + 4 < n {
            let to = (at + 4 + self.random(40)).min(n - 1);
            windows.push((at, to, self.random(usize::MAX) as u64 | 1));
            at = to + self.random(20);
        }
        let one = |&(from, to, seed): &(usize, usize, u64)| -> Option<Gain> {
            let moves = self
                .rejoin(path, (from, to), to - from, budget, seed, None)
                .ok()?;
            (moves != path.moves[from..to]).then_some(Gain { from, to, moves })
        };
        let others: Vec<Gain> = windows.par_iter().with_max_len(1).filter_map(one).collect();
        self.take_all(path, others).unwrap_or_else(|| path.clone())
    }

    /// Forces the path to do something else with the items in a few places, even if it gets a
    /// little longer: in a window, one layout of the path is forbidden.
    fn kick(&mut self, path: &Path, budget: usize) -> Option<Path> {
        let n = path.len();
        if n < 12 {
            return None;
        }
        let layout = |i: usize| {
            let mut bytes = Vec::new();
            self.codec.layout(&path.states[i], &mut bytes);
            bytes
        };
        let places: Vec<(usize, usize, usize, u64)> = {
            let mut random = |below| {
                self.seed = self.seed.wrapping_add(0x9e3779b97f4a7c15);
                (mix(self.seed) % below as u64) as usize
            };
            (0..24)
                .map(|_| {
                    let at = 2 + random(n - 4);
                    let from = at.saturating_sub(2 + random(25));
                    let to = (at + 2 + random(25)).min(n - 1);
                    (from, at, to, random(usize::MAX) as u64 | 1)
                })
                .collect()
        };
        let one = |&(from, at, to, seed): &(usize, usize, usize, u64)| -> Option<Gain> {
            let avoid = layout(at);
            if avoid == layout(from) || avoid == layout(to) {
                return None;
            }
            let most = to - from + 8;
            let moves = (self.rejoin(path, (from, to), most, budget, seed, Some(&avoid))).ok()?;
            Some(Gain { from, to, moves })
        };
        let mut found: Vec<Gain> = (places.par_iter().with_max_len(1))
            .filter_map(one)
            .collect();
        // One or two of them, not always the cheapest.
        found.sort_by_key(|g| g.moves.len() as isize - (g.to - g.from) as isize);
        let first = self.random(found.len().min(6));
        let mut gains = vec![found.into_iter().nth(first)?];
        gains.sort_by_key(|g| g.from);
        self.path(&self.splice(path, &gains).ok()?).ok()
    }

    /// Kicks the path and repairs it, again and again. Goes on from results that are not much
    /// longer than the best.
    pub fn wander(
        &mut self,
        mut best: Path,
        rounds: usize,
        budget: usize,
        found: &mut impl FnMut(&Path, &str),
    ) -> Path {
        let modes = [
            Mode {
                same_critters: true,
                near: None,
                weight: 4,
            },
            FULL,
        ];
        let mut now = best.clone();
        for _ in 0..rounds {
            if self.late() {
                break;
            }
            let Some(mut p) = self.kick(&now, budget) else {
                continue;
            };
            loop {
                let n = p.len();
                if let Some(q) = self.straighten(&p, budget / 20) {
                    p = q;
                }
                for mode in modes {
                    while !self.late()
                        && let Some(q) = self.pass(&p, mode, budget, false)
                    {
                        p = q;
                    }
                }
                if p.len() >= n || self.late() {
                    break;
                }
            }
            if p.len() < best.len() {
                best = p.clone();
                self.gained();
                found(&best, "wander");
            }
            let slack = best.len() / 100 + self.random(3);
            now = if p.len() <= best.len() + slack {
                p
            } else {
                best.clone()
            };
        }
        best
    }

    /// Searches over the whole room that keep the items near the known path, farther and
    /// farther from it, as long as one takes no more than `budget` states.
    pub fn whole(
        &mut self,
        mut path: Path,
        budget: usize,
        found: &mut impl FnMut(&Path, &str),
    ) -> Path {
        let mut depth = 0;
        while depth < 100 && !self.late() {
            let mode = Mode {
                same_critters: false,
                near: Some(depth),
                weight: 4,
            };
            let (n, first) = (path.len(), path.keys[0]);
            let far = path.far(0, n, mode);
            let window = if self.reach(&path, mode)[0] == n {
                Window::Proven
            } else if self
                .stopped
                .get(&(mode, first, far))
                .is_some_and(|&b| b >= budget)
            {
                Window::Unknown(false)
            } else {
                self.window(&path, 0, n, mode, budget, true)
            };
            match &window {
                Window::Proven => self.note_proven(mode, first, far),
                Window::Unknown(true) => self.note_stopped(mode, first, far, budget),
                _ => {}
            }
            self.write();
            match window {
                Window::Shorter(m) => match self.path(&m) {
                    // The path has changed, and what is near it.
                    Ok(p) => {
                        path = p;
                        self.gained();
                        found(&path, &format!("whole {depth}"));
                    }
                    Err(e) => {
                        eprintln!("{}: {e}", self.rules.level.name);
                        break;
                    }
                },
                Window::Proven => depth += 1,
                Window::Unknown(_) => break,
            }
        }
        path
    }

    /// Improves until nothing more is found or time runs out.
    pub fn improve(
        &mut self,
        mut path: Path,
        rounds: usize,
        budgets: &[usize],
        whole: usize,
        mut found: impl FnMut(&Path, &str),
    ) -> Path {
        let mode = |same_critters, near, weight| Mode {
            same_critters,
            near,
            weight,
        };
        let modes = [
            mode(true, None, 12),
            mode(false, None, 8),
            mode(true, Some(1), 4),
            mode(true, None, 4),
            mode(false, Some(1), 4),
            FULL,
        ];
        let mut idle = 0;
        while idle < rounds && !self.late() {
            let before = path.len();
            for &budget in budgets {
                // What took long without a gain gets more the next time.
                let budget = budget << idle.min(3);
                loop {
                    let n = path.len();
                    if let Some(p) = self.straighten(&path, budget / 4) {
                        path = p;
                        self.gained();
                        found(&path, &format!("{} straighten", budget / 4));
                    }
                    for mode in modes {
                        while !self.late()
                            && let Some(p) = self.pass(&path, mode, budget, false)
                        {
                            path = p;
                            self.gained();
                            found(&path, &format!("{budget} {mode:?}"));
                        }
                    }
                    // Once more if that was worth it.
                    if self.late() || path.len() * 100 > n * 98 {
                        break;
                    }
                }
                let n = path.len();
                for _ in 0..4 {
                    if !self.late() {
                        path = self.drift(&path, budget / 4);
                    }
                }
                path = self.shuffle(&path, path.len() * 20, idle % 2 == 0);
                if path.len() < n {
                    self.gained();
                    found(&path, "drift");
                }
            }
            if whole > 0 {
                path = self.whole(path, whole, &mut found);
            }
            path = self.wander(path, 50 << idle.min(4), budgets[0], &mut found);
            idle = if path.len() < before { 0 } else { idle + 1 };
        }
        path
    }
}

/// The set of gains without overlaps that saves most.
fn best_together(mut gains: Vec<Gain>, n: usize) -> Vec<Gain> {
    gains.sort_by_key(|g| g.to);
    // best[i]: most saved using windows within 0..i, and the last gain used.
    let mut best: Vec<(usize, Option<usize>)> = vec![(0, None); n + 1];
    let mut next = 0;
    for i in 1..=n {
        best[i] = (best[i - 1].0, None);
        while next < gains.len() && gains[next].to == i {
            let g = &gains[next];
            let saved = best[g.from].0 + g.saved();
            if saved > best[i].0 {
                best[i] = (saved, Some(next));
            }
            next += 1;
        }
    }
    let mut chosen = Vec::new();
    let mut i = n;
    while i > 0 {
        match best[i].1 {
            Some(g) => {
                chosen.push(g);
                i = gains[g].from;
            }
            None => i -= 1,
        }
    }
    let mut out: Vec<Option<Gain>> = gains.into_iter().map(Some).collect();
    chosen
        .into_iter()
        .rev()
        .map(|g| out[g].take().unwrap())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::load_all;
    use crate::store;

    /// The stored solution of a small room, a shortest one.
    fn with_room(f: impl FnOnce(Improver, Path)) {
        let Some(level) = load_all().into_iter().find(|l| l.name == "CrabTutorial1") else {
            return;
        };
        let moves = store::read(&store::folder(), &level).unwrap().moves;
        let rules = Rules::new(std::sync::Arc::new(level)).unwrap();
        let codec = Codec::new(&rules).unwrap();
        let improver = Improver::new(&rules, &codec, true);
        let path = improver.path(&moves).unwrap();
        f(improver, path);
    }

    /// The path with two more steps somewhere that change nothing for the rest.
    /// Not by `path`, which leaves them out itself.
    fn with_detour(improver: &Improver, path: &Path) -> Path {
        let steps = (0..improver.rules.critters as u8).flat_map(|c| Dir::ALL.map(|d| (c, d)));
        let pairs: Vec<_> = (steps.clone())
            .flat_map(|a| steps.clone().map(move |b| [a, b]))
            .collect();
        (0..path.len())
            .flat_map(|at| pairs.iter().map(move |pair| (at, *pair)))
            .find_map(|(at, pair)| {
                let mut moves = path.moves.clone();
                moves.splice(at..at, pair);
                (improver.replay(&moves).ok()).filter(|p| p.len() == path.len() + 2)
            })
            .expect("two steps too many")
    }

    /// `straighten` leaves out a detour, but does not look again where it found nothing with as
    /// many states.
    #[test]
    fn straighten_remembers_where_nothing_was() {
        with_room(|mut improver, shortest| {
            let path = with_detour(&improver, &shortest);
            // The seed says how long the stretches are.
            let seed = improver.seed;
            let found = improver.straighten(&path, 1000).unwrap();
            assert_eq!(found.len(), shortest.len());
            assert!(!improver.no_detour.is_empty());

            for from in 0..path.len() {
                for to in from + 1..=path.len() {
                    let stretch = (path.keys[from], path.keys[to], to - from);
                    improver.no_detour.insert(stretch, (1000, false));
                }
            }
            improver.seed = seed;
            assert!(improver.straighten(&path, 1000).is_none());
            improver.seed = seed;
            assert!(improver.straighten(&path, 1001).is_some());
        });
    }

    /// Where searches take all their states, longer stretches from there are not tried.
    #[test]
    fn straighten_stops_where_searches_are_too_large() {
        with_room(|mut improver, path| {
            assert!(improver.straighten(&path, 2).is_none());
            let mut full: HashMap<u64, usize> = HashMap::new();
            for (stretch, _) in improver.no_detour.iter().filter(|(_, (_, full))| *full) {
                *full.entry(stretch.0).or_default() += 1;
            }
            assert_eq!(full.values().max(), Some(&FULL_IN_A_ROW));
        });
    }

    /// Windows from a start go on beyond those known to hold nothing, not only from the first.
    #[test]
    fn windows_grow_beyond_the_known_ones() {
        with_room(|mut improver, path| {
            let (from, len) = (8, 16);
            for from in 0..=from {
                let far = path.far(from, from + len, FULL);
                improver.note_proven(FULL, path.keys[from], far);
            }
            improver.usual.insert((FULL, 100_000), len);
            assert!(improver.pass(&path, FULL, 100_000, false).is_none());
            let longest = improver.proven[&(FULL, path.keys[from])]
                .iter()
                .map(|f| f.1);
            assert!(longest.max() > Some(len as u32));
        });
    }
}
