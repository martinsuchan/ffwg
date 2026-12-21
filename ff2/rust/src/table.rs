//! The visited set of the search by layers (`layers`): hash tables that store only the part of a
//! number that its place does not already tell. After the first game's solver
//! (solver/docs/050 and 053), without what that needs for the way fish face.
//!
//! A [`Table`] is made of 64-byte lines. `home` turns a number into a line and a rest, and
//! `number` turns them back, so the rest alone tells the number within its line. The table is
//! therefore exact: two numbers are never taken for one. Every line has its own lock bit, so all
//! threads insert at once.
//!
//! A table can also *forget*: a full line then drops its oldest number for a new one, but none of
//! the layer being filled. What it holds is still exact, but a number it forgot counts as new again.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::*};

const WORDS: usize = 8;
const LINE_BYTES: u64 = 64;
/// Each 16-bit lane of a word set to 1.
const LANES: u64 = 0x0001_0001_0001_0001;
/// In a line's first lane: the lock bit, and below it the layer of its last number modulo
/// [`LAYERS`], how many of its numbers are from before that layer, and how many there are.
const LOCK: u64 = 0x8000;
const HEAD: u64 = 0x7FFF;
const COUNT: u64 = 31;
const OLD_AT: u32 = 5;
const LAYER_AT: u32 = 10;
const LAYERS: u32 = 32;
/// So that no line takes a layer for the one `LAYERS` before it, a table that forgets brings all
/// lines up to date this often.
const REFRESH: u32 = 24;
/// Bits of a rest kept beside its 16-bit tag, at most.
const MOST_EXTRA: u32 = 32;

/// Lanes 1..=slots hold the low 16 bits of each rest (the tag), the bits after them the
/// remaining `extra` bits of each.
#[repr(align(64))]
struct Line([AtomicU64; WORDS]);

#[derive(Clone, Copy)]
pub struct Home {
    line: u64,
    rest: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Insert {
    New,
    Known,
    /// Not in the line, and no room for it there. A line never empties, so from then on the
    /// number belongs elsewhere. (If the table forgets, it may come back to the line later, and
    /// is then stored twice.)
    Full,
}

pub struct Table {
    lines: Box<[Line]>,
    /// Rests are below this.
    rests: u64,
    extra: u32,
    slots: usize,
    /// A full line drops its oldest number for a new one.
    forgets: bool,
}

/// Bits stored per number, and numbers per line.
fn layout(rests: u64) -> (u32, usize) {
    let bits = (64 - (rests - 1).leading_zeros()).max(16);
    (bits, (496 / bits as usize).min(COUNT as usize))
}

fn line_count(space: u64, bytes: u64) -> u64 {
    // At most enough for every number there is, and not so few that rests get too long.
    (bytes / LINE_BYTES)
        .min(space.div_ceil(16))
        .max(space.div_ceil(1 << (16 + MOST_EXTRA)))
}

impl Table {
    /// A table of about `bytes` for numbers below `space`. `None` if there is no memory.
    fn new(space: u64, bytes: u64) -> Option<Table> {
        let lines = line_count(space, bytes);
        let rests = space.div_ceil(lines);
        let (bits, slots) = layout(rests.max(2));
        Some(Table {
            lines: zeroed_lines(lines as usize)?,
            rests,
            extra: bits - 16,
            slots,
            forgets: false,
        })
    }

    pub fn bytes(&self) -> u64 {
        self.lines.len() as u64 * LINE_BYTES
    }

    /// Numbers it can hold.
    pub fn slots(&self) -> u64 {
        self.lines.len() as u64 * self.slots as u64
    }

    /// How far a rest moves its number from line `number / rests`.
    #[inline(always)]
    fn shift(&self, rest: u64) -> u64 {
        let mut h = (rest + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^= h >> 32;
        h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
        ((h as u128 * self.lines.len() as u128) >> 64) as u64
    }

    #[inline(always)]
    fn home(&self, number: u64) -> Home {
        let (first, rest) = (number / self.rests, number % self.rests);
        let line = first + self.shift(rest);
        let n = self.lines.len() as u64;
        Home {
            line: if line >= n { line - n } else { line },
            rest,
        }
    }

    /// The number that `home` sends here.
    fn number(&self, h: Home) -> u64 {
        let shift = self.shift(h.rest);
        let n = self.lines.len() as u64;
        let first = if h.line >= shift {
            h.line - shift
        } else {
            h.line + n - shift
        };
        first * self.rests + h.rest
    }

    /// How many of a line's numbers are from before `layer`.
    #[inline(always)]
    fn old(head: u64, layer: u32) -> usize {
        let of_layer = (head & HEAD) >> LAYER_AT == u64::from(layer % LAYERS);
        (if of_layer {
            head >> OLD_AT & COUNT
        } else {
            head & COUNT
        }) as usize
    }

    /// Makes all numbers of some lines older than `layer`, which has none yet. Nothing may be
    /// inserting meanwhile.
    fn refresh(&self, lines: Range<usize>, layer: u32) {
        for line in &self.lines[lines] {
            let word = line.0[0].load(Relaxed);
            let n = word & COUNT;
            if n > 0 {
                let head = u64::from(layer % LAYERS) << LAYER_AT | n << OLD_AT | n;
                line.0[0].store(word & !HEAD | head, Relaxed);
            }
        }
    }

    /// Any thread may insert at any time; each line has its own lock. `layer` is the one being
    /// filled.
    #[inline]
    fn insert(&self, h: Home, layer: u32) -> Insert {
        let line = &self.lines[h.line as usize].0;
        let mut head = line[0].load(Relaxed);
        loop {
            if head & LOCK != 0 {
                std::hint::spin_loop();
                head = line[0].load(Relaxed);
                continue;
            }
            match line[0].compare_exchange_weak(head, head | LOCK, Acquire, Relaxed) {
                Ok(_) => break,
                Err(now) => head = now,
            }
        }
        let mut words = [head; WORDS];
        for (w, l) in words.iter_mut().zip(line).skip(1) {
            *w = l.load(Relaxed);
        }
        let mut n = (head & COUNT) as usize;
        if self.find(&words, n, h.rest) {
            line[0].store(head, Release);
            return Insert::Known;
        }
        let mut old = Self::old(head, layer);
        if n == self.slots {
            if !self.forgets || old == 0 {
                line[0].store(head, Release);
                return Insert::Full;
            }
            let mut left = [words[0] & (LOCK | HEAD), 0, 0, 0, 0, 0, 0, 0];
            for slot in 1..n {
                self.put(&mut left, slot - 1, self.rest(&words, slot));
            }
            words = left;
            (n, old) = (n - 1, old - 1);
        }
        self.put(&mut words, n, h.rest);
        for (l, w) in line.iter().zip(words).skip(1) {
            l.store(w, Relaxed);
        }
        let head = u64::from(layer % LAYERS) << LAYER_AT | (old as u64) << OLD_AT | (n + 1) as u64;
        line[0].store(words[0] & !(LOCK | HEAD) | head, Release);
        Insert::New
    }

    /// Is the rest among the first `n` of a line?
    #[inline(always)]
    fn find(&self, words: &[u64; WORDS], n: usize, rest: u64) -> bool {
        // The lanes with the tag of the number: a zero lane of w ^ tag. Lanes above a match can
        // show up wrongly, so each is looked at again below.
        let wanted = (rest & 0xFFFF) * LANES;
        let mut equal = [0u64; WORDS];
        let mut any = 0;
        for (e, w) in equal.iter_mut().zip(words) {
            let x = w ^ wanted;
            *e = x.wrapping_sub(LANES) & !x & (LANES << 15);
            any |= *e;
        }
        if any == 0 {
            return false;
        }
        for (i, e) in equal.iter_mut().enumerate() {
            while *e != 0 {
                let lane = i * 4 + e.trailing_zeros() as usize / 16;
                *e &= *e - 1;
                // Lane 0 is the head, and lanes past the last number hold other bits.
                if (1..=n).contains(&lane) && self.rest(words, lane - 1) == rest {
                    return true;
                }
            }
        }
        false
    }

    #[inline(always)]
    fn extra_at(&self, slot: usize) -> usize {
        (1 + self.slots) * 16 + slot * self.extra as usize
    }

    #[inline(always)]
    fn rest(&self, words: &[u64; WORDS], slot: usize) -> u64 {
        let lane = slot + 1;
        let tag = words[lane / 4] >> (lane % 4 * 16) & 0xFFFF;
        if self.extra == 0 {
            return tag;
        }
        let at = self.extra_at(slot);
        let (i, b) = (at / 64, at % 64);
        let mut v = words[i] >> b;
        if b + self.extra as usize > 64 {
            v |= words[i + 1] << (64 - b);
        }
        tag | (v & ((1 << self.extra) - 1)) << 16
    }

    /// Writes a rest into a slot that is all zeros.
    #[inline(always)]
    fn put(&self, words: &mut [u64; WORDS], slot: usize, rest: u64) {
        let lane = slot + 1;
        words[lane / 4] |= (rest & 0xFFFF) << (lane % 4 * 16);
        if self.extra != 0 {
            let at = self.extra_at(slot);
            let (i, b) = (at / 64, at % 64);
            words[i] |= (rest >> 16) << b;
            if b + self.extra as usize > 64 {
                words[i + 1] |= (rest >> 16) >> (64 - b);
            }
        }
    }

    /// The numbers in some lines. Nothing may be inserting meanwhile.
    fn numbers(&self, lines: Range<usize>) -> impl Iterator<Item = u64> + '_ {
        lines.flat_map(move |i| {
            let words: [u64; WORDS] = std::array::from_fn(|w| self.lines[i].0[w].load(Relaxed));
            (0..(words[0] & COUNT) as usize).map(move |slot| {
                self.number(Home {
                    line: i as u64,
                    rest: self.rest(&words, slot),
                })
            })
        })
    }

    /// Writes to every page once, so that the memory is really there: the memory guard would take
    /// pages not yet touched for pages the system has taken away.
    fn touch(&self, threads: usize) {
        in_chunks(self, threads, |lines| {
            for line in lines.step_by(4096 / LINE_BYTES as usize) {
                self.lines[line].0[0].fetch_or(0, Relaxed);
            }
        });
    }
}

fn zeroed_lines(n: usize) -> Option<Box<[Line]>> {
    let layout = std::alloc::Layout::array::<Line>(n).ok()?;
    assert!(n > 0);
    // SAFETY: the layout is that of `[Line; n]` and not empty, and a Line of zero bytes is
    // valid. The box frees the memory with the same layout.
    unsafe {
        let p = std::alloc::alloc_zeroed(layout) as *mut Line;
        if p.is_null() {
            None
        } else {
            Some(Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n)))
        }
    }
}

const STASHES: usize = 256;
/// Numbers in ordinary hash sets before they get a wide table.
const MOST_STASHED: u64 = 1 << 17;

/// The set of visited states. Their numbers count up from 0 with the layouts found so far, so the
/// `main` table is made for the numbers below `main_space` only, which makes its rests short.
/// Larger numbers, and those that find their line full, go to the `wide` tables, one after
/// another, and in the end to ordinary hash sets.
pub struct Visited {
    main: Table,
    main_space: u64,
    wide: Vec<Table>,
    /// Every number is below this.
    space: u64,
    /// The layer being filled.
    layer: u32,
    stash: Vec<Mutex<HashSet<u64>>>,
    stashed: AtomicU64,
    /// Numbers stored, the forgotten ones included; whoever inserts adds to it.
    pub len: AtomicU64,
    /// The main table should grow once this many numbers are stored.
    pub grow_at: u64,
}

impl Visited {
    /// `main` and `wide` are the bytes of the tables; no wide table if 0. `None` if there is no
    /// memory.
    pub fn new(main_space: u64, space: u64, main: u64, wide: u64) -> Option<Visited> {
        Some(Visited {
            main: Table::new(main_space, main)?,
            main_space,
            wide: if wide > 0 {
                vec![Table::new(space, wide)?]
            } else {
                Vec::new()
            },
            space,
            layer: 0,
            stash: (0..STASHES).map(|_| Mutex::default()).collect(),
            stashed: AtomicU64::new(0),
            len: AtomicU64::new(0),
            grow_at: u64::MAX,
        })
    }

    /// The space to give a main table of `bytes` that is to take numbers below `wanted`: at least
    /// that, and as much more as costs no further bit per number.
    pub fn main_space_for(wanted: u64, space: u64, bytes: u64) -> u64 {
        let lines = (bytes / LINE_BYTES).max(1);
        let bits = (64 - (wanted.div_ceil(lines) - 1).leading_zeros()).max(16);
        space.min(lines.saturating_mul(1 << bits))
    }

    pub fn main(&self) -> &Table {
        &self.main
    }

    /// From now on the main table forgets its oldest numbers when it is full. All it holds so far
    /// counts as old.
    pub fn forget(&mut self, threads: usize) {
        self.main.forgets = true;
        in_chunks(&self.main, threads, |lines| {
            self.main.refresh(lines, self.layer)
        });
    }

    pub fn bytes(&self) -> u64 {
        // A slot of the standard hash set is the number and one control byte.
        let stash = |s: &Mutex<HashSet<u64>>| s.lock().unwrap().capacity() as u64 * 8 / 7 * 9;
        self.main.bytes()
            + self.wide.iter().map(Table::bytes).sum::<u64>()
            + self.stash.iter().map(stash).sum::<u64>()
    }

    pub fn len(&self) -> u64 {
        self.len.load(Relaxed)
    }

    /// From now on numbers of `layer` are inserted, the one after the last.
    pub fn begin_layer(&mut self, layer: u32, threads: usize) {
        self.layer = layer;
        if self.main.forgets && layer.is_multiple_of(REFRESH) {
            in_chunks(&self.main, threads, |lines| self.main.refresh(lines, layer));
        }
    }

    /// The ordinary hash sets hold many numbers, at several times the bytes each.
    pub fn needs_wide(&self) -> bool {
        self.stashed.load(Relaxed) > MOST_STASHED
    }

    /// Bytes for the next wide table. Each is larger than the last, as a lookup may have to go
    /// through all of them.
    pub fn next_wide(&self) -> u64 {
        let have: u64 = self.wide.iter().map(Table::bytes).sum();
        (self.main.bytes() / 16).max(have / 2).max(1 << 20)
    }

    /// Where a number belongs in the main table, whose line is fetched ahead of the
    /// [`insert`](Self::insert); `None` if it does not go there.
    #[inline(always)]
    pub fn home(&self, number: u64) -> Option<Home> {
        debug_assert!(number < self.space);
        if number >= self.main_space {
            return None;
        }
        let home = self.main.home(number);
        crate::search::prefetch(&self.main.lines[home.line as usize]);
        Some(home)
    }

    /// True if the number, with its [`home`](Self::home), was new.
    #[inline]
    pub fn insert(&self, number: u64, home: Option<Home>) -> bool {
        match home.map(|h| self.main.insert(h, self.layer)) {
            Some(Insert::New) => true,
            Some(Insert::Known) => false,
            Some(Insert::Full) | None => self.insert_wide(number),
        }
    }

    fn insert_wide(&self, number: u64) -> bool {
        for t in &self.wide {
            match t.insert(t.home(number), self.layer) {
                Insert::New => return true,
                Insert::Known => return false,
                Insert::Full => {}
            }
        }
        let stash = &self.stash[(number.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize];
        let new = stash.lock().unwrap().insert(number);
        if new {
            self.stashed.fetch_add(1, Relaxed);
        }
        new
    }

    /// Adds a wide table and moves the ordinary hash sets into it. False: no memory.
    pub fn add_wide(&mut self, bytes: u64, threads: usize) -> bool {
        let Some(t) = Table::new(self.space, bytes) else {
            return false;
        };
        t.touch(threads);
        self.wide.push(t);
        let stash: Vec<HashSet<u64>> = self
            .stash
            .iter_mut()
            .map(|s| std::mem::take(s.get_mut().unwrap()))
            .collect();
        self.stashed.store(0, Relaxed);
        each(stash.len(), threads, |i| {
            for &number in &stash[i] {
                // Earlier wide tables have no room for it, or it would be there.
                self.insert_wide(number);
            }
        });
        true
    }

    /// Makes the system provide the memory of the tables now, on all threads.
    pub fn touch(&self, threads: usize) {
        for t in std::iter::once(&self.main).chain(&self.wide) {
            t.touch(threads);
        }
    }

    /// Copies every number of `from` into this empty set. They all count as older than the layer
    /// being filled.
    pub fn take_over(&mut self, from: &Visited, threads: usize) {
        const CHUNK: usize = 4096;

        self.touch(threads);
        self.layer = from.layer.wrapping_sub(1);
        let tables = std::iter::once(&from.main).chain(&from.wide);
        let jobs: Vec<(&Table, usize)> = tables
            .flat_map(|t| (0..t.lines.len()).step_by(CHUNK).map(move |l| (t, l)))
            .collect();
        let copied = AtomicU64::new(0);
        each(jobs.len() + STASHES, threads, |i| {
            // Homes are looked up some numbers ahead, so that their lines are on their way.
            let mut pending: Vec<(u64, Option<Home>)> = Vec::with_capacity(64);
            let mut n = 0;
            let mut flush = |pending: &mut Vec<(u64, Option<Home>)>| {
                let insert = |(number, home)| u64::from(self.insert(number, home));
                n += pending.drain(..).map(insert).sum::<u64>();
            };
            let mut add = |number| {
                pending.push((number, self.home(number)));
                if pending.len() == 64 {
                    flush(&mut pending);
                }
            };
            match jobs.get(i) {
                Some(&(t, l)) => t
                    .numbers(l..(l + CHUNK).min(t.lines.len()))
                    .for_each(&mut add),
                None => {
                    let stash = from.stash[i - jobs.len()].lock().unwrap();
                    stash.iter().for_each(|&number| add(number));
                }
            }
            flush(&mut pending);
            copied.fetch_add(n, Relaxed);
        });
        let copied = copied.into_inner();
        assert_eq!(copied, from.len(), "states lost while the table grew");
        self.len.store(copied, Relaxed);
        self.layer = from.layer;
    }
}

/// Runs `f` on all lines of a table, some at a time, on several threads.
fn in_chunks(t: &Table, threads: usize, f: impl Fn(Range<usize>) + Sync) {
    const CHUNK: usize = 1 << 16;
    let n = t.lines.len();
    each(n.div_ceil(CHUNK), threads, |i| {
        f(i * CHUNK..((i + 1) * CHUNK).min(n))
    });
}

/// Runs `f(0)`..`f(n - 1)` on several threads.
fn each(n: usize, threads: usize, f: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    let work = || {
        loop {
            let i = next.fetch_add(1, Relaxed);
            if i >= n {
                return;
            }
            f(i);
        }
    };
    if threads <= 1 || n <= 1 {
        return work();
    }
    std::thread::scope(|scope| {
        for _ in 0..threads.min(n) {
            scope.spawn(work);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pseudo-random numbers below `space`, always the same.
    fn numbers(space: u64, n: usize) -> Vec<u64> {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let next = |_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % space
        };
        (0..n).map(next).collect()
    }

    #[test]
    fn a_table_holds_exactly_what_was_inserted() {
        // From rests of 16 bits and nothing else to the longest ones.
        for (space, bytes) in [
            (1, 1 << 12),
            (5_000, 1 << 12),
            (1 << 22, 1 << 16),
            (1 << 40, 1 << 18),
            (1 << 47, 1 << 18),
            ((1 << 62) + 12345, 1 << 20),
        ] {
            let t = Table::new(space, bytes).unwrap();
            let mut kept = HashSet::new();
            let (mut known, mut full) = (0, 0);
            for k in numbers(space, t.slots() as usize) {
                let home = t.home(k);
                assert_eq!(t.number(home), k, "space {space}");
                match t.insert(home, 0) {
                    Insert::New => assert!(kept.insert(k), "space {space}: {k} twice"),
                    Insert::Known => {
                        assert!(kept.contains(&k), "space {space}: {k} was never inserted");
                        known += 1;
                    }
                    Insert::Full => {
                        assert!(!kept.contains(&k));
                        full += 1;
                    }
                }
            }
            for &k in &kept {
                assert_eq!(t.insert(t.home(k), 0), Insert::Known);
            }
            let listed: HashSet<u64> = t.numbers(0..t.lines.len()).collect();
            assert_eq!(listed, kept, "space {space}");
            assert!(known > 0 || space > 1 << 30);
            assert!(
                full > 0 || space < 1 << 30,
                "space {space}: no line filled up"
            );
        }
    }

    #[test]
    fn threads_inserting_the_same_numbers_agree_on_who_was_first() {
        let (space, all) = (1 << 44, numbers(1 << 44, 300_000));
        // Half of the numbers are beyond the main table's space, and it is too small.
        let mut set = Visited::new(1 << 43, space, 1 << 18, 1 << 16).unwrap();
        for round in 0..2 {
            let new: u64 = std::thread::scope(|scope| {
                let work = || -> u64 {
                    all.iter()
                        .map(|&k| u64::from(set.insert(k, set.home(k))))
                        .sum()
                };
                let handles: Vec<_> = (0..8).map(|_| scope.spawn(work)).collect();
                handles.into_iter().map(|h| h.join().unwrap()).sum()
            });
            let distinct = all.iter().collect::<HashSet<_>>().len() as u64;
            assert_eq!(new, if round == 0 { distinct } else { 0 });
            set.len.fetch_add(new, Relaxed);
        }
        assert!((set.main.numbers(0..set.main.lines.len()).count() as u64) < set.len() / 2);
        assert!(set.needs_wide() && set.add_wide(1 << 21, 4) && !set.needs_wide());
        let mut larger = Visited::new(space, space, 1 << 21, 0).unwrap();
        larger.take_over(&set, 4);
        assert_eq!(larger.len(), set.len());
        for s in [&set, &larger] {
            assert!(all.iter().all(|&k| !s.insert(k, s.home(k))));
        }
    }

    /// A forgetful table holds the last numbers, says nothing of a number it never got, and loses
    /// none of the layer being filled.
    #[test]
    fn a_full_line_forgets_its_oldest_number() {
        // Rests of 16 bits, and longer ones.
        for (space, bytes) in [(1 << 22, 1 << 12), (1 << 40, 1 << 12)] {
            let mut set = Visited::new(space, space, bytes, 0).unwrap();
            set.forget(1);
            // What a line should hold: rests and their layers, the oldest first.
            let mut lines: Vec<Vec<(u64, u32)>> = vec![Vec::new(); set.main.lines.len()];
            let (mut forgotten, mut full, mut again) = (0, 0, 0);
            let mut seen = HashSet::new();
            let mut last = 0;
            for (i, k) in numbers(space, 60_000).into_iter().enumerate() {
                // Layers of very different sizes: some fill a line on their own.
                let layer = (i as f64).sqrt() as u32 / 8;
                let k = if i % 3 == 0 { k } else { k % 2048 };
                if layer != last {
                    set.begin_layer(layer, 2);
                    last = layer;
                }
                let t = &set.main;
                let h = t.home(k);
                let line = &mut lines[h.line as usize];
                let expected = if line.iter().any(|&(r, _)| r == h.rest) {
                    Insert::Known
                } else if line.len() == t.slots && line[0].1 == layer {
                    Insert::Full
                } else {
                    Insert::New
                };
                assert_eq!(t.insert(h, layer), expected, "space {space}, number {k}");
                full += u32::from(expected == Insert::Full);
                if expected == Insert::New {
                    if line.len() == t.slots {
                        line.remove(0);
                        forgotten += 1;
                    }
                    line.push((h.rest, layer));
                    again += u32::from(!seen.insert(k));
                }
            }
            let t = &set.main;
            let held: HashSet<u64> = t.numbers(0..t.lines.len()).collect();
            let all = |(i, line): (usize, &Vec<(u64, u32)>)| {
                let home = |&(rest, _): &(u64, u32)| {
                    t.number(Home {
                        line: i as u64,
                        rest,
                    })
                };
                line.iter().map(home).collect::<Vec<_>>()
            };
            assert_eq!(held, lines.iter().enumerate().flat_map(all).collect());
            assert!(last > 24 && forgotten > 1000 && again > 100, "{full}");
        }
    }

    #[test]
    fn the_main_space_uses_up_its_last_bit() {
        let (space, bytes) = (1 << 54, 1 << 30);
        assert_eq!(Visited::main_space_for(1, space, 0), 1 << 16);
        for wanted in [1, 1 << 30, (1 << 40) + 1, 1 << 45] {
            let main = Visited::main_space_for(wanted, space, bytes);
            assert!(main >= wanted && main <= space);
            let bits = |space: u64| layout(space.div_ceil(bytes / LINE_BYTES)).0;
            assert_eq!(bits(main), bits(wanted));
        }
    }
}
