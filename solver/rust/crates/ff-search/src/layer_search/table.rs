//! The visited set of the layer search (solver/docs/050): hash tables that store
//! only the part of a key that its position does not already tell.
//!
//! A [`Table`] is made of 64-byte lines. `home` turns a key into a line number and
//! a rest, and `key` turns them back, so the rest alone identifies the key within
//! its line. The table is therefore exact: two keys are never taken for one. Every
//! line has its own lock bit, so all threads insert at once.
//!
//! Keys that differ only in their lowest bits, the ways the fish face, are *kin* and
//! share a line. A key is turned away not only if it is there already, but also if
//! kin of an earlier layer is (solver/docs/051 says why that is safe, and why kin of
//! the same layer has to be kept). Keys are added to a line in the order of the
//! layers, so it is enough for a line to know how many of its keys are older than
//! the layer it last got one in.
//!
//! A table can also *forget* (solver/docs/053): a full line then drops its oldest key for
//! a new one. What it holds is still exact, but a key it forgot counts as new again.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::*};

const WORDS: usize = 8;
const LINE_BYTES: u64 = 64;
/// Each 16-bit lane of a word set to 1.
const LANES: u64 = 0x0001_0001_0001_0001;
/// In a line's first lane: the lock bit, and below it the layer of its last key
/// modulo [`LAYERS`], the number of keys from before that layer, and that of all keys.
const LOCK: u64 = 0x8000;
const HEAD: u64 = 0x7FFF;
const COUNT: u64 = 31;
const OLD_AT: u32 = 5;
const LAYER_AT: u32 = 10;
const LAYERS: u32 = 32;
/// So that no line takes a layer for the one `LAYERS` before it, all lines are
/// brought up to date this often.
const REFRESH: u32 = 24;
/// Bits of a rest kept beside its 16-bit tag, at most.
const MAX_EXTRA: u32 = 32;

/// Lanes 1..=slots hold the low 16 bits of each rest (the tag), the bits after
/// them the remaining `extra` bits of each.
#[repr(align(64))]
struct Line([AtomicU64; WORDS]);

#[derive(Clone, Copy)]
pub struct Home {
    line: u64,
    rest: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Insert {
    New,
    Known,
    /// Not in the line, and no room for it there. A line never empties, so from
    /// then on the key belongs elsewhere. (If the table forgets, it may come back to the
    /// line later, and is then stored twice.)
    Full,
}

/// Why a key is inserted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Why {
    /// The search has reached it. `Known` if it or older kin is there.
    Reached,
    /// It is not. This asks whether it would be turned away in a later layer, so any
    /// kin is enough.
    Asked,
    /// It moves here from another table, older keys before those of this layer.
    /// `Known` only if it is there itself.
    Moved { old: bool },
}

pub struct Table {
    lines: Box<[Line]>,
    /// Rests are below this.
    rests: u64,
    extra: u32,
    slots: usize,
    /// Kin differ only in this many of the lowest bits.
    kin: u32,
    /// A full line drops its oldest key for a new one.
    forgets: bool,
}

/// Bits stored per key, and keys per line.
fn layout(rests: u64) -> (u32, usize) {
    let bits = (64 - (rests - 1).leading_zeros()).max(16);
    (bits, (496 / bits as usize).min(COUNT as usize))
}

fn line_count(space: u64, bytes: u64) -> u64 {
    // At most enough for every key there is, and not so few that rests get too long.
    (bytes / LINE_BYTES).min(space.div_ceil(16)).max(space.div_ceil(1 << (16 + MAX_EXTRA)))
}

impl Table {
    /// A table of about `bytes` for keys below `space`. `None` if there is no memory.
    pub fn new(space: u64, bytes: u64, kin: u32) -> Option<Table> {
        let lines = line_count(space, bytes);
        let rests = space.div_ceil(lines).next_multiple_of(1 << kin);
        let (bits, slots) = layout(rests);
        Some(Table { lines: zeroed_lines(lines as usize)?, rests, extra: bits - 16, slots, kin, forgets: false })
    }

    pub fn bytes(&self) -> u64 {
        self.lines.len() as u64 * LINE_BYTES
    }

    /// Keys it can hold.
    pub fn slots(&self) -> u64 {
        self.lines.len() as u64 * self.slots as u64
    }

    pub fn lines(&self) -> usize {
        self.lines.len()
    }

    /// Writes to every page once, so that the memory is really there: the memory
    /// guard would take pages not yet touched for pages the system has taken away.
    pub fn touch(&self, lines: Range<usize>) {
        for line in lines.step_by(4096 / LINE_BYTES as usize) {
            self.lines[line].0[0].fetch_or(0, Relaxed);
        }
    }

    /// How far a rest moves its key from line `key / rests`. The same for all kin.
    #[inline(always)]
    fn shift(&self, rest: u64) -> u64 {
        let mut h = ((rest >> self.kin) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^= h >> 32;
        h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
        ((h as u128 * self.lines.len() as u128) >> 64) as u64
    }

    #[inline(always)]
    pub fn home(&self, key: u64) -> Home {
        let (first, rest) = (key / self.rests, key % self.rests);
        let line = first + self.shift(rest);
        let n = self.lines.len() as u64;
        Home { line: if line >= n { line - n } else { line }, rest }
    }

    /// The key that `home` sends here.
    fn key(&self, h: Home) -> u64 {
        let shift = self.shift(h.rest);
        let first = if h.line >= shift { h.line - shift } else { h.line + self.lines.len() as u64 - shift };
        first * self.rests + h.rest
    }

    /// Asks the processor to fetch the line an insert is about to need.
    #[inline(always)]
    pub fn prefetch(&self, h: Home) {
        let line: *const Line = &self.lines[h.line as usize];
        // SAFETY: a prefetch is a hint; it reads nothing into the program and cannot fault.
        #[cfg(target_arch = "aarch64")]
        unsafe {
            std::arch::asm!("prfm pstl1keep, [{}]", in(reg) line, options(nostack, preserves_flags));
        }
        // SAFETY: as above.
        #[cfg(target_arch = "x86_64")]
        unsafe {
            std::arch::x86_64::_mm_prefetch(line as *const i8, std::arch::x86_64::_MM_HINT_T0);
        }
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
        let _ = line;
    }

    /// How many of a line's keys are from before `layer`.
    #[inline(always)]
    fn old(head: u64, layer: u32) -> usize {
        let of_layer = (head & HEAD) >> LAYER_AT == u64::from(layer % LAYERS);
        (if of_layer { head >> OLD_AT & COUNT } else { head & COUNT }) as usize
    }

    /// Makes all keys of some lines older than `layer`, which has none yet. Nothing
    /// may be inserting meanwhile.
    fn refresh(&self, lines: Range<usize>, layer: u32) {
        for line in &self.lines[lines] {
            let word = line.0[0].load(Relaxed);
            let n = word & COUNT;
            if n > 0 {
                line.0[0].store(word & !HEAD | u64::from(layer % LAYERS) << LAYER_AT | n << OLD_AT | n, Relaxed);
            }
        }
    }

    /// Any thread may insert at any time; each line has its own lock. `layer` is the
    /// one being filled.
    #[inline]
    fn insert(&self, h: Home, layer: u32, why: Why) -> Insert {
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
        let mut old = Self::old(head, layer);
        let tag = h.rest & 0xFFFF;

        // The lanes with the tag of the key or of its kin: a zero lane of w ^ tag but
        // for the lowest bits. Lanes above a match can show up wrongly, so each is
        // looked at again below.
        let wanted = tag * LANES;
        let kin = ((1 << self.kin) - 1) * LANES;
        let mut equal = [0u64; WORDS];
        let mut any = 0;
        for (e, w) in equal.iter_mut().zip(&words) {
            let x = (w ^ wanted) & !kin;
            *e = x.wrapping_sub(LANES) & !x & (LANES << 15);
            any |= *e;
        }
        if any != 0 {
            for (i, e) in equal.iter_mut().enumerate() {
                while *e != 0 {
                    let lane = i * 4 + e.trailing_zeros() as usize / 16;
                    *e &= *e - 1;
                    // Lane 0 is the head, and lanes past the last key hold other bits.
                    if !(1..=n).contains(&lane) {
                        continue;
                    }
                    let rest = self.rest(&words, lane - 1);
                    let kin_counts = why == Why::Asked || why == Why::Reached && lane <= old;
                    if rest == h.rest || kin_counts && rest >> self.kin == h.rest >> self.kin {
                        line[0].store(head, Release);
                        return Insert::Known;
                    }
                }
            }
        }
        if n == self.slots && !(self.forgets && old > 0) {
            line[0].store(head, Release);
            return Insert::Full;
        }
        if why == Why::Asked {
            line[0].store(head, Release);
            return Insert::New;
        }
        if n == self.slots {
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
        let old = if why == (Why::Moved { old: true }) {
            assert!(old == n, "layer search: an older state moved after a newer one");
            n + 1
        } else {
            old
        };
        let head = u64::from(layer % LAYERS) << LAYER_AT | (old as u64) << OLD_AT | (n + 1) as u64;
        line[0].store(words[0] & !(LOCK | HEAD) | head, Release);
        Insert::New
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

    /// The keys in some lines that are from before `layer`, or those that are not.
    /// Nothing may be inserting meanwhile.
    fn keys(&self, lines: Range<usize>, layer: u32, old: bool) -> impl Iterator<Item = u64> + '_ {
        lines.flat_map(move |i| {
            let words: [u64; WORDS] = std::array::from_fn(|w| self.lines[i].0[w].load(Relaxed));
            let (first_new, n) = (Self::old(words[0], layer), (words[0] & COUNT) as usize);
            (if old { 0..first_new } else { first_new..n })
                .map(move |slot| self.key(Home { line: i as u64, rest: self.rest(&words, slot) }))
        })
    }
}

fn zeroed_lines(n: usize) -> Option<Box<[Line]>> {
    let layout = std::alloc::Layout::array::<Line>(n).ok()?;
    assert!(n > 0);
    // SAFETY: the layout is that of `[Line; n]` and not empty, and a Line of zero
    // bytes is valid. The box frees the memory with the same layout.
    unsafe {
        let p = std::alloc::alloc_zeroed(layout) as *mut Line;
        if p.is_null() { None } else { Some(Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n))) }
    }
}

const STASHES: usize = 256;
/// Keys in ordinary hash sets before they get a wide table.
const MAX_STASHED: u64 = 1 << 17;

/// The set of visited states. Keys count up from 0 with the item layouts found so
/// far ([`StateNumber`](super::number::StateNumber)), so the `main` table is made
/// for the keys below `main_space` only, which makes its rests short. Larger keys,
/// and those that find their line full, go to the `wide` tables, one after another,
/// and in the end to ordinary hash sets.
pub struct Visited {
    main: Table,
    main_space: u64,
    wide: Vec<Table>,
    /// Every key is below this.
    space: u64,
    /// Kin differ only in this many of the lowest bits.
    kin: u32,
    /// The layer being filled.
    layer: u32,
    /// Key -> its layer, or an earlier one if it moved here from a table.
    stash: Vec<Mutex<HashMap<u64, u32>>>,
    stashed: AtomicU64,
    /// Keys stored, the forgotten ones included; whoever inserts adds to it.
    pub len: AtomicU64,
    /// The main table should grow once this many keys are stored.
    pub grow_at: u64,
}

impl Visited {
    /// `main` and `wide` are the bytes of the tables; no wide table if 0. Keys that
    /// differ only in the `kin` lowest bits are kin. `None` if there is no memory.
    pub fn new(main_space: u64, space: u64, main: u64, wide: u64, kin: u32) -> Option<Visited> {
        Some(Visited {
            main: Table::new(main_space, main, kin)?,
            main_space,
            wide: if wide > 0 { vec![Table::new(space, wide, kin)?] } else { Vec::new() },
            space,
            kin,
            layer: 0,
            stash: (0..STASHES).map(|_| Mutex::new(HashMap::new())).collect(),
            stashed: AtomicU64::new(0),
            len: AtomicU64::new(0),
            grow_at: u64::MAX,
        })
    }

    /// The space to give a main table of `bytes` that is to take keys below `wanted`:
    /// at least that, and as much more as costs no further bit per key.
    pub fn main_space_for(wanted: u64, space: u64, bytes: u64) -> u64 {
        let lines = (bytes / LINE_BYTES).max(1);
        let bits = (64 - (wanted.div_ceil(lines) - 1).leading_zeros()).max(16);
        space.min(lines.saturating_mul(1 << bits))
    }

    pub fn main(&self) -> &Table {
        &self.main
    }

    /// From now on the main table forgets its oldest keys when it is full.
    pub fn forget(&mut self) {
        self.main.forgets = true;
    }

    pub fn bytes(&self) -> u64 {
        // A slot of the standard hash map is the key, the layer and one control byte.
        let stash = self.stash.iter().map(|s| lock(s).capacity() as u64 * 8 / 7 * 17).sum::<u64>();
        self.main.bytes() + self.wide.iter().map(Table::bytes).sum::<u64>() + stash
    }

    pub fn len(&self) -> u64 {
        self.len.load(Relaxed)
    }

    /// From now on keys of `layer` are inserted, the one after the last.
    pub fn begin_layer(&mut self, layer: u32, threads: usize) {
        self.layer = layer;
        if layer.is_multiple_of(REFRESH) {
            for t in std::iter::once(&self.main).chain(&self.wide) {
                in_chunks(t, threads, |lines| t.refresh(lines, layer));
            }
        }
    }

    /// The ordinary hash sets hold many keys, at several times the bytes each.
    pub fn needs_wide(&self) -> bool {
        self.stashed.load(Relaxed) > MAX_STASHED
    }

    /// Bytes for the next wide table. Each is larger than the last, as a lookup may
    /// have to go through all of them.
    pub fn next_wide(&self) -> u64 {
        let have: u64 = self.wide.iter().map(Table::bytes).sum();
        (self.main.bytes() / 16).max(have / 2).max(1 << 20)
    }

    /// Where a key belongs in the main table, whose line is fetched ahead of the
    /// [`insert`](Self::insert); `None` if it does not go there.
    #[inline(always)]
    pub fn home(&self, key: u64) -> Option<Home> {
        debug_assert!(key < self.space);
        if key >= self.main_space {
            return None;
        }

        let home = self.main.home(key);
        self.main.prefetch(home);
        Some(home)
    }

    /// True if the key, with its [`home`](Self::home), was new, and so was all its
    /// kin before this layer.
    #[inline]
    pub fn insert(&self, key: u64, home: Option<Home>) -> bool {
        self.insert_as(key, home, Why::Reached)
    }

    /// Whether the key would be turned away in any layer after this one.
    #[inline]
    pub fn is_known_later(&self, key: u64, home: Option<Home>) -> bool {
        !self.insert_as(key, home, Why::Asked)
    }

    #[inline]
    fn insert_as(&self, key: u64, home: Option<Home>, why: Why) -> bool {
        match home.map(|h| self.main.insert(h, self.layer, why)) {
            Some(Insert::New) => true,
            Some(Insert::Known) => false,
            Some(Insert::Full) | None => self.insert_wide(key, why),
        }
    }

    fn insert_wide(&self, key: u64, why: Why) -> bool {
        for t in &self.wide {
            match t.insert(t.home(key), self.layer, why) {
                Insert::New => return true,
                Insert::Known => return false,
                Insert::Full => {}
            }
        }

        let first = key >> self.kin << self.kin;
        let mut stash = lock(&self.stash[(first.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize]);
        let known = |k: u64| {
            stash.get(&k).is_some_and(|&l| k == key || why == Why::Asked || why == Why::Reached && l < self.layer)
        };
        if (first..first + (1 << self.kin)).any(known) {
            return false;
        }

        if why == Why::Asked {
            return true;
        }

        let old = why == Why::Moved { old: true };
        stash.insert(key, self.layer - u32::from(old));
        self.stashed.fetch_add(1, Relaxed);
        true
    }

    /// Adds a wide table and moves the ordinary hash sets into it. False: no memory.
    pub fn add_wide(&mut self, bytes: u64, threads: usize) -> bool {
        let Some(t) = Table::new(self.space, bytes, self.kin) else { return false };
        touch(&t, threads);
        self.wide.push(t);
        let stash: Vec<HashMap<u64, u32>> = self.stash.iter_mut().map(|s| std::mem::take(&mut *lock(s))).collect();
        self.stashed.store(0, Relaxed);
        for old in [true, false] {
            each(stash.len(), threads, |i| {
                for (&key, _) in stash[i].iter().filter(|&(_, &l)| (l < self.layer) == old) {
                    // Earlier wide tables have no room for it, or it would be there.
                    self.insert_wide(key, Why::Moved { old });
                }
            });
        }

        true
    }

    /// Makes the system provide the memory of the tables now, on all threads.
    pub fn touch(&self, threads: usize) {
        for t in std::iter::once(&self.main).chain(&self.wide) {
            touch(t, threads);
        }
    }

    /// Copies every key of `from` into this empty set.
    pub fn take_over(&mut self, from: &Visited, threads: usize) {
        self.layer = from.layer;
        self.touch(threads);
        let copied = self.copy(from, threads, true) + self.copy(from, threads, false);
        assert_eq!(copied, from.len(), "layer search: states lost while the table grew");
        self.len.store(copied, Relaxed);
    }

    /// Copies the keys from before this layer, or those of it.
    fn copy(&self, from: &Visited, threads: usize, old: bool) -> u64 {
        const CHUNK: usize = 4096;

        let tables: Vec<&Table> = std::iter::once(&from.main).chain(&from.wide).collect();
        let mut jobs: Vec<(&Table, usize)> = Vec::new();
        for t in tables {
            jobs.extend((0..t.lines()).step_by(CHUNK).map(|l| (t, l)));
        }

        let copied = AtomicU64::new(0);
        each(jobs.len() + STASHES, threads, |i| {
            // Homes are looked up a few keys ahead, so that their lines are on their way.
            let mut pending: Vec<(u64, Option<Home>)> = Vec::with_capacity(64);
            let mut n = 0;
            let mut flush = |pending: &mut Vec<(u64, Option<Home>)>| {
                let insert = |(key, home)| u64::from(self.insert_as(key, home, Why::Moved { old }));
                n += pending.drain(..).map(insert).sum::<u64>();
            };
            let mut add = |key| {
                pending.push((key, self.home(key)));
                if pending.len() == 64 {
                    flush(&mut pending);
                }
            };
            match jobs.get(i) {
                Some(&(t, l)) => t.keys(l..(l + CHUNK).min(t.lines()), self.layer, old).for_each(&mut add),
                None => {
                    let stash = lock(&from.stash[i - jobs.len()]);
                    stash.iter().filter(|&(_, &l)| (l < self.layer) == old).for_each(|(&key, _)| add(key));
                }
            }

            flush(&mut pending);
            copied.fetch_add(n, Relaxed);
        });
        copied.into_inner()
    }
}

/// A panic while a stash is held ends the search anyway.
fn lock(stash: &Mutex<HashMap<u64, u32>>) -> std::sync::MutexGuard<'_, HashMap<u64, u32>> {
    stash.lock().unwrap_or_else(|e| e.into_inner())
}

fn touch(t: &Table, threads: usize) {
    in_chunks(t, threads, |lines| t.touch(lines));
}

/// Runs `f` on all lines of a table, some at a time, on several threads.
fn in_chunks(t: &Table, threads: usize, f: impl Fn(Range<usize>) + Sync) {
    const CHUNK: usize = 1 << 16;
    each(t.lines().div_ceil(CHUNK), threads, |i| f(i * CHUNK..((i + 1) * CHUNK).min(t.lines())));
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
    use std::collections::HashSet;

    use super::*;

    /// Deterministic pseudo-random keys below `space`.
    fn keys(space: u64, n: usize) -> Vec<u64> {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x % space
            })
            .collect()
    }

    #[test]
    fn a_table_holds_exactly_what_was_inserted() {
        // From rests of 16 bits and nothing else to the longest ones.
        for (space, bytes) in
            [(5_000, 1 << 12), (1 << 22, 1 << 16), (1 << 40, 1 << 18), (1 << 47, 1 << 18), ((1 << 62) + 12345, 1 << 20)]
        {
            let t = Table::new(space, bytes, 0).unwrap();
            let mut kept = HashSet::new();
            let (mut known, mut full) = (0, 0);
            for k in keys(space, t.slots() as usize) {
                let home = t.home(k);
                assert_eq!(t.key(home), k, "space {space}");
                match t.insert(home, 0, Why::Reached) {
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
                assert_eq!(t.insert(t.home(k), 0, Why::Reached), Insert::Known);
            }

            let listed: HashSet<u64> = t.keys(0..t.lines(), 0, false).collect();
            assert_eq!(listed, kept, "space {space}");
            assert!(known > 0 || space > 1 << 30);
            assert!(full > 0 || space < 1 << 30, "space {space}: no line filled up");
        }
    }

    #[test]
    fn threads_inserting_the_same_keys_agree_on_who_was_first() {
        let (space, keys) = (1 << 44, keys(1 << 44, 300_000));
        // Half of the keys are beyond the main table's space, and it is too small.
        let mut set = Visited::new(1 << 43, space, 1 << 18, 1 << 16, 0).unwrap();
        for round in 0..2 {
            let new: u64 = std::thread::scope(|scope| {
                let work = || keys.iter().map(|&k| u64::from(set.insert(k, set.home(k)))).sum::<u64>();
                let handles: Vec<_> = (0..8).map(|_| scope.spawn(work)).collect();
                handles.into_iter().map(|h| h.join().unwrap()).sum()
            });
            let distinct = keys.iter().collect::<HashSet<_>>().len() as u64;
            assert_eq!(new, if round == 0 { distinct } else { 0 });
            set.len.fetch_add(new, Relaxed);
        }

        assert!((set.main.keys(0..set.main.lines(), 0, false).count() as u64) < set.len() / 2);
        assert!(set.needs_wide() && set.add_wide(1 << 21, 4) && !set.needs_wide());
        let mut larger = Visited::new(space, space, 1 << 21, 0, 0).unwrap();
        larger.take_over(&set, 4);
        assert_eq!(larger.len(), set.len());
        for s in [&set, &larger] {
            assert!(keys.iter().all(|&k| !s.insert(k, s.home(k))));
        }
    }

    /// A forgetful table holds the last keys, says nothing of a key it never got, and
    /// loses none of the layer being filled.
    #[test]
    fn a_full_line_forgets_its_oldest_key() {
        const KIN: u32 = 2;
        // Rests of 16 bits, and longer ones.
        for (space, bytes) in [(1 << 22, 1 << 12), (1 << 40, 1 << 12)] {
            let mut t = Table::new(space, bytes, KIN).unwrap();
            t.forgets = true;
            // What a line should hold: rests and their layers, the oldest first.
            let mut lines: Vec<Vec<(u64, u32)>> = vec![Vec::new(); t.lines()];
            let (mut forgotten, mut full, mut again) = (0, 0, 0);
            let mut seen = HashSet::new();
            for (i, k) in keys(space >> 6, 60_000).into_iter().enumerate() {
                // Layers of very different sizes: some fill a line on their own.
                let layer = (i as f64).sqrt() as u32 / 8;
                let k = if i % 3 == 0 { k } else { (k % 512) << KIN | (k & 3) };
                let h = t.home(k);
                let line = &mut lines[h.line as usize];
                if i > 0 && layer.is_multiple_of(REFRESH) && layer != ((i - 1) as f64).sqrt() as u32 / 8 {
                    t.refresh(0..t.lines(), layer);
                }

                let older_kin = line.iter().any(|&(r, l)| r >> KIN == h.rest >> KIN && l < layer);
                let known = older_kin || line.iter().any(|&(r, _)| r == h.rest);
                let any_kin = line.iter().any(|&(r, _)| r >> KIN == h.rest >> KIN);
                let is_full = line.len() == t.slots && line[0].1 == layer;
                let asked = if any_kin { Insert::Known } else { [Insert::New, Insert::Full][usize::from(is_full)] };
                assert_eq!(t.insert(h, layer, Why::Asked), asked, "space {space}, key {k}");
                let expected = if known { Insert::Known } else { asked };
                let expected = if !known && any_kin && !is_full { Insert::New } else { expected };
                let expected = if !known && is_full { Insert::Full } else { expected };
                assert_eq!(t.insert(h, layer, Why::Reached), expected, "space {space}, key {k}");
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

            let last = (59_999f64).sqrt() as u32 / 8;
            let held: HashSet<u64> = [true, false].iter().flat_map(|&old| t.keys(0..t.lines(), last, old)).collect();
            let all = |(i, line): (usize, &Vec<(u64, u32)>)| {
                line.iter().map(|&(rest, _)| t.key(Home { line: i as u64, rest })).collect::<Vec<_>>()
            };
            assert_eq!(held, lines.iter().enumerate().flat_map(all).collect(), "space {space}");
            assert!(forgotten > 1000 && again > 100, "space {space}: {forgotten} {again} {full}");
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

    /// Against the rule written out: a key is new unless it or older kin is there.
    /// Over more layers than a line can tell apart, in tables that fill up, overflow
    /// and grow within a layer.
    #[test]
    fn older_kin_turns_a_key_away_and_kin_of_the_same_layer_does_not() {
        const KIN: u32 = 2;
        for (space, main) in [(1 << 14, 1 << 11), (1 << 40, 1 << 11), (1 << 40, 1 << 16)] {
            let mut set = Visited::new(space / 2, space, main, 0, KIN).unwrap();
            let mut first: HashMap<u64, (u32, u8)> = HashMap::new();
            let mut all = keys(1 << 14, 60_000);
            all.iter_mut().for_each(|k| *k = (((*k >> KIN) * (space >> 14)) << KIN) | (*k & 3));
            let (mut same_layer, mut turned_away, mut grown) = (0, 0, 0);
            // Few keys per layer at first, so that lines go without one for long.
            let mut rest = &all[..];
            let mut layer = 0;
            while !rest.is_empty() {
                let (now, later) = rest.split_at((1 + layer as usize * 4).min(rest.len()));
                rest = later;
                for (i, &k) in now.iter().enumerate() {
                    let (since, facings) = first.entry(k >> KIN).or_insert((layer, 0));
                    let bit = 1 << (k & 3);
                    let new = *since == layer && *facings & bit == 0;
                    same_layer += u32::from(new && *facings != 0);
                    turned_away += u32::from(!new && *facings & bit == 0);
                    assert_eq!(set.is_known_later(k, set.home(k)), *facings != 0, "space {space}, key {k}");
                    assert_eq!(set.insert(k, set.home(k)), new, "space {space}, layer {layer}, key {k}");
                    if new {
                        *facings |= bit;
                        set.len.fetch_add(1, Relaxed);
                    }

                    if i == now.len() / 2 && layer % 40 == 39 {
                        if layer % 80 == 39 {
                            assert!(set.add_wide(1 << 12, 3));
                        } else {
                            let (bytes, wide) = (set.main.bytes() * 2, 1 << 10);
                            let mut larger = Visited::new(space / 2, space, bytes, wide, KIN).unwrap();
                            larger.take_over(&set, 3);
                            set = larger;
                        }

                        grown += 1;
                    }
                }

                layer += 1;
                set.begin_layer(layer, 3);
            }

            let kept: u32 = first.values().map(|(_, facings)| facings.count_ones()).sum();
            assert_eq!(set.len(), u64::from(kept));
            assert!(
                layer > 3 * LAYERS && same_layer > 5 && turned_away > 1000 && grown > 2,
                "{layer} {same_layer} {turned_away} {grown}"
            );
        }
    }
}
