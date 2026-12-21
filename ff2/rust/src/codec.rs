//! States as small keys. A key has two parts:
//!
//! - the *layout*: where the items are and which stars are left. It changes rarely, so each
//!   layout is stored once in `Layouts` and named by a number;
//! - the *critters*: their places, packed into one integer.
//!
//! A place is a number in the table of places the mover can ever reach. Movers that cannot be
//! told apart (equal items, critters of one species) are sorted, so that states differing only
//! in their order have the same key.

use crate::level::*;
use crate::physics::{Rules, State};
use hashbrown::HashTable;
use std::hash::Hasher;
use std::sync::Mutex;

pub type Critters = u128;

struct Places {
    /// Cell -> code, 0 for cells out of reach. Code 0 means "not in the room".
    code: Vec<u16>,
    /// Code -> cell.
    cell: Vec<i32>,
    bits: u32,
}

pub struct Codec<'a> {
    rules: &'a Rules,
    places: Vec<Places>,
    /// Mover -> table.
    table: Vec<usize>,
    /// Groups of equal movers, in mover order.
    critter_classes: Vec<Vec<usize>>,
    item_classes: Vec<Vec<usize>>,
    pub star_bits: u32,
    pub critter_bits: u32,
    pub layout_bytes: usize,
}

impl<'a> Codec<'a> {
    pub fn new(rules: &'a Rules) -> Result<Codec<'a>, String> {
        let objects = &rules.level.objects;
        let n = rules.movers.len();
        let same = |a: usize, b: usize| {
            let (p, q) = (
                &objects[rules.movers[a].object],
                &objects[rules.movers[b].object],
            );
            let beams = |o: &Object| {
                let mut b: Vec<_> = o.beams.iter().map(|b| (b.x, b.y, b.dir as u8)).collect();
                b.sort();
                b
            };
            p.critter == q.critter
                && p.weight == q.weight
                && p.goal == q.goal
                && p.dangerous == q.dangerous
                && p.shape == q.shape
                && beams(p) == beams(q)
        };
        let mut classes: Vec<Vec<usize>> = Vec::new();
        for m in 0..n {
            match classes.iter_mut().find(|c| same(c[0], m)) {
                Some(c) => c.push(m),
                None => classes.push(vec![m]),
            }
        }
        let mut places = Vec::new();
        let mut table = vec![0; n];
        for class in &classes {
            for &m in class {
                table[m] = places.len();
            }
            places.push(reach(rules, class));
        }
        let (critter_classes, item_classes): (Vec<_>, Vec<_>) =
            classes.into_iter().partition(|c| c[0] < rules.critters);
        let bits = |classes: &[Vec<usize>]| -> u32 {
            classes
                .iter()
                .map(|c| places[table[c[0]]].bits * c.len() as u32)
                .sum()
        };
        let snails = rules
            .movers
            .iter()
            .filter(|m| m.species == Some(Species::Snail))
            .count();
        let critter_bits = bits(&critter_classes) + 2 * snails as u32;
        if critter_bits > 128 {
            return Err(format!(
                "{}: {critter_bits} bits of critters",
                rules.level.name
            ));
        }
        let star_bits = rules.stars.len() as u32;
        let layout_bytes = (bits(&item_classes) + star_bits).div_ceil(8) as usize;
        Ok(Codec {
            rules,
            places,
            table,
            critter_classes,
            item_classes,
            star_bits,
            critter_bits,
            layout_bytes,
        })
    }

    /// Cells where mover `m` can ever be.
    pub fn places(&self, m: usize) -> &[i32] {
        &self.places[self.table[m]].cell[1..]
    }

    /// Equal movers have the same table number.
    pub fn table_of(&self, m: usize) -> usize {
        self.table[m]
    }

    /// Mover `m` and all movers equal to it.
    pub fn equal_to(&self, m: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.table.len()).filter(move |&k| self.table[k] == self.table[m])
    }

    /// Cells from which mover `m` leaves the room, or has left it: those partly outside, and
    /// those next to the room that it enters from completely inside.
    pub fn exits(&self, m: usize) -> Vec<i32> {
        let r = self.rules;
        let (w, h) = (r.level.width, r.level.height);
        let mut out = Vec::new();
        for &p in self.places(m) {
            if r.partly_outside(m, p) {
                out.push(p);
                continue;
            }
            for q in [p - 1, p + 1, p - r.stride, p + r.stride] {
                let (x, y) = (r.x(q), r.y(q));
                let gone = x + r.movers[m].w < 1 || x >= w || y + r.movers[m].h < 1 || y >= h;
                if gone && r.fits_walls(m, q) {
                    out.push(q);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn reachable(&self, m: usize, cell: i32) -> bool {
        self.places[self.table[m]].code[cell as usize] != 0
    }

    fn code(&self, s: &State, m: usize) -> u64 {
        if s.placed >> m & 1 == 0 {
            return 0;
        }
        let code = self.places[self.table[m]].code[s.pos[m] as usize];
        assert!(
            code != 0,
            "{}: mover {m} in an impossible place, {},{}",
            self.rules.level.name,
            self.rules.x(s.pos[m]),
            self.rules.y(s.pos[m])
        );
        code as u64
    }

    pub fn critters(&self, s: &State) -> Critters {
        let mut out: Critters = 0;
        for class in &self.critter_classes {
            let t = &self.places[self.table[class[0]]];
            let snail = self.rules.movers[class[0]].species == Some(Species::Snail);
            let width = t.bits + if snail { 2 } else { 0 };
            let code = |m: usize| {
                let c = self.code(s, m);
                if !snail {
                    c
                } else if c == 0 {
                    0
                } else {
                    c << 2 | s.stick[m] as u64
                }
            };
            if let [m] = class[..] {
                out = out << width | code(m) as Critters;
                continue;
            }
            let mut codes = [0u64; 8];
            for (c, &m) in codes.iter_mut().zip(class) {
                *c = code(m);
            }
            codes[..class.len()].sort_unstable();
            for &c in &codes[..class.len()] {
                out = out << width | c as Critters;
            }
        }
        out
    }

    /// Values of one critter of this class in `critter_number`: its place, and for a snail also
    /// what it sticks to.
    fn critter_values(&self, class: &[usize]) -> (&Places, u64) {
        let t = &self.places[self.table[class[0]]];
        let snail = self.rules.movers[class[0]].species == Some(Species::Snail);
        (t, if snail { 4 } else { 1 })
    }

    /// Every `critter_number` is below this; `None` if that takes more than 64 bits.
    pub fn critter_space(&self) -> Option<u64> {
        self.critter_classes.iter().try_fold(1u64, |space, class| {
            let (t, sides) = self.critter_values(class);
            class.iter().try_fold(space, |space, _| {
                space.checked_mul(t.cell.len() as u64 * sides)
            })
        })
    }

    /// The critters of `s` as a number without the gaps that `critters` has. Equal exactly for
    /// states with equal `critters`.
    pub fn critter_number(&self, s: &State) -> u64 {
        let mut out = 0;
        for class in &self.critter_classes {
            let (t, sides) = self.critter_values(class);
            let values = t.cell.len() as u64 * sides;
            let value = |m: usize| match (self.code(s, m), sides) {
                (c, 1) => c,
                (0, _) => 0,
                (c, _) => c * sides + s.stick[m] as u64,
            };
            if let [m] = class[..] {
                out = out * values + value(m);
                continue;
            }
            let mut all = [0u64; 8];
            for (v, &m) in all.iter_mut().zip(class) {
                *v = value(m);
            }
            all[..class.len()].sort_unstable();
            for &v in &all[..class.len()] {
                out = out * values + v;
            }
        }
        out
    }

    /// Fill the critters' part of `s` from their number.
    pub fn place_critter_number(&self, mut number: u64, s: &mut State) {
        for class in self.critter_classes.iter().rev() {
            let (t, sides) = self.critter_values(class);
            for &m in class.iter().rev() {
                if sides > 1 {
                    s.stick[m] = Dir::ALL[(number % sides) as usize];
                    number /= sides;
                }
                let places = t.cell.len() as u64;
                let code = (number % places) as usize;
                number /= places;
                if code == 0 {
                    s.placed &= !(1 << m);
                } else {
                    s.placed |= 1 << m;
                    s.pos[m] = t.cell[code];
                }
            }
        }
    }

    /// Fill the critters' part of `s` from a key.
    pub fn place_critters(&self, mut key: Critters, s: &mut State) {
        for class in self.critter_classes.iter().rev() {
            let t = &self.places[self.table[class[0]]];
            let snail = self.rules.movers[class[0]].species == Some(Species::Snail);
            for &m in class.iter().rev() {
                if snail {
                    s.stick[m] = Dir::ALL[(key & 3) as usize];
                    key >>= 2;
                }
                let code = (key & ((1 << t.bits) - 1)) as usize;
                key >>= t.bits;
                if code == 0 {
                    s.placed &= !(1 << m);
                } else {
                    s.placed |= 1 << m;
                    s.pos[m] = t.cell[code];
                }
            }
        }
    }

    /// The layout of `s` as bytes (`layout_bytes` of them).
    pub fn layout(&self, s: &State, out: &mut Vec<u8>) {
        out.clear();
        let mut acc = s.stars;
        let mut have = self.star_bits;
        let mut put = |value: u64, bits: u32| {
            acc |= value << have;
            have += bits;
            while have >= 8 {
                out.push(acc as u8);
                acc >>= 8;
                have -= 8;
            }
        };
        let mut codes = [0u64; 64];
        for class in &self.item_classes {
            let bits = self.places[self.table[class[0]]].bits;
            let codes = &mut codes[..class.len()];
            for (c, &m) in codes.iter_mut().zip(class) {
                *c = self.code(s, m);
            }
            codes.sort_unstable();
            for &c in codes.iter() {
                put(c, bits);
            }
        }
        if have > 0 {
            out.push(acc as u8);
        }
        debug_assert_eq!(out.len(), self.layout_bytes);
    }

    /// Fill the items and stars of `s` from a layout.
    pub fn place_layout(&self, bytes: &[u8], s: &mut State) {
        let mut acc = 0u64;
        let mut have = 0;
        let mut rest = bytes.iter();
        let mut take = |bits: u32| -> u64 {
            while have < bits {
                acc |= (*rest.next().unwrap() as u64) << have;
                have += 8;
            }
            let v = acc & ((1 << bits) - 1);
            acc >>= bits;
            have -= bits;
            v
        };
        s.stars = take(self.star_bits);
        for class in &self.item_classes {
            let t = &self.places[self.table[class[0]]];
            for &m in class {
                let code = take(t.bits) as usize;
                if code == 0 {
                    s.placed &= !(1 << m);
                } else {
                    s.placed |= 1 << m;
                    s.pos[m] = t.cell[code];
                }
            }
        }
    }
}

/// Every place the movers of a class can get to, moving over anything but walls.
fn reach(rules: &Rules, class: &[usize]) -> Places {
    let m = class[0];
    let mover = &rules.movers[m];
    let (w, h) = (rules.level.width, rules.level.height);
    // An item stays in the room as long as a snail on it does, even one cell outside.
    let snails = rules
        .movers
        .iter()
        .any(|m| m.species == Some(Species::Snail));
    let slack = (mover.species.is_none() && snails) as i32;
    let allowed = |p: i32| {
        let (x, y) = (rules.x(p), rules.y(p));
        let near =
            x + mover.w + slack >= 1 && x < w + slack && y + mover.h + slack >= 1 && y < h + slack;
        near && rules.fits_walls(m, p)
    };
    let mut seen = vec![false; rules.walls.len()];
    let mut todo: Vec<i32> = Vec::new();
    for &m in class {
        if rules.start.placed >> m & 1 != 0 && !seen[rules.start.pos[m] as usize] {
            seen[rules.start.pos[m] as usize] = true;
            todo.push(rules.start.pos[m]);
        }
    }
    while let Some(p) = todo.pop() {
        for step in [-1, 1, -rules.stride, rules.stride] {
            let q = p + step;
            if !seen[q as usize] && allowed(q) {
                seen[q as usize] = true;
                todo.push(q);
            }
        }
    }
    let mut code = vec![0; seen.len()];
    let mut cell = vec![0];
    for p in (0..seen.len()).filter(|&p| seen[p]) {
        code[p] = cell.len() as u16;
        cell.push(p as i32);
    }
    let bits = usize::BITS - (cell.len() - 1).leading_zeros();
    Places { code, cell, bits }
}

pub fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    h.write(bytes);
    mix(h.finish())
}

/// Finalizer of splitmix64.
#[inline]
pub fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

#[inline]
pub fn hash_state(layout: u32, critters: Critters) -> u64 {
    let a = mix(critters as u64 ^ (layout as u64).wrapping_mul(0x9e3779b97f4a7c15));
    if critters >> 64 == 0 {
        a
    } else {
        mix(a ^ (critters >> 64) as u64)
    }
}

const SHARD_BITS: u32 = 7;

#[derive(Default)]
struct Shard {
    index: HashTable<u32>,
    bytes: Vec<u8>,
    hashes: Vec<u64>,
    tags: Vec<u32>,
}

impl Shard {
    /// Number and tag of a layout.
    #[inline]
    fn find(&self, hash: u64, bytes: &[u8]) -> Option<(u32, u32)> {
        let at = |i: u32| i as usize * bytes.len();
        let same = |&i: &u32| &self.bytes[at(i)..at(i + 1)] == bytes;
        let &i = self.index.find(hash, same)?;
        Some((i, self.tags[i as usize]))
    }
}

/// All layouts met so far; shared by the threads of a search.
pub struct Layouts {
    size: usize,
    shards: Vec<Mutex<Shard>>,
}

impl Layouts {
    pub fn new(size: usize) -> Layouts {
        Layouts {
            size,
            shards: (0..1 << SHARD_BITS).map(|_| Mutex::default()).collect(),
        }
    }

    /// The number of a layout. The numbers depend on the order of the calls, so a search with
    /// several threads does not always find the same one of several shortest solutions.
    ///
    /// Each layout carries a tag, made by `tag` when the layout is first met. That may take long,
    /// so nobody has to wait for it; two threads that meet a layout at once both make its tag.
    pub fn intern(&self, bytes: &[u8], tag: impl FnOnce() -> u32) -> (u32, u32) {
        let hash = hash_bytes(bytes);
        let which = hash >> (64 - SHARD_BITS);
        let shard = &self.shards[which as usize];
        let id = |local: u32| local << SHARD_BITS | which as u32;
        let known = shard.lock().unwrap().find(hash, bytes);
        if let Some(i) = known {
            return (id(i.0), i.1);
        }
        let tag = tag();
        let shard = &mut *shard.lock().unwrap();
        if let Some(i) = shard.find(hash, bytes) {
            return (id(i.0), i.1);
        }
        let i = shard.hashes.len() as u32;
        assert!(i < 1 << (32 - SHARD_BITS), "too many layouts");
        let all = &mut shard.bytes;
        if all.len() + self.size > all.capacity() {
            // Grow by a quarter: doubling wastes too much at this size.
            all.reserve_exact((all.len() / 4).max(64 * self.size.max(1)));
        }
        all.extend_from_slice(bytes);
        shard.hashes.push(hash);
        shard.tags.push(tag);
        let hashes = &shard.hashes;
        (shard.index).insert_unique(hash, i, |&i| hashes[i as usize]);
        (id(i), tag)
    }

    /// Writes the bytes of a layout to `out` and returns its tag.
    pub fn get(&self, id: u32, out: &mut Vec<u8>) -> u32 {
        let shard = self.shards[(id & ((1 << SHARD_BITS) - 1)) as usize]
            .lock()
            .unwrap();
        let i = (id >> SHARD_BITS) as usize;
        out.clear();
        out.extend_from_slice(&shard.bytes[i * self.size..(i + 1) * self.size]);
        shard.tags[i]
    }

    pub fn len(&self) -> usize {
        self.shards
            .iter()
            .map(|s| s.lock().unwrap().hashes.len())
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn memory(&self) -> usize {
        let one = |s: &Mutex<Shard>| {
            let s = s.lock().unwrap();
            s.bytes.capacity() + s.hashes.capacity() * 12 + s.index.capacity() * 5
        };
        self.shards.iter().map(one).sum()
    }
}
