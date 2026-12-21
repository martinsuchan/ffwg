//! Lower bound for rooms where a marked object has to be moved (`Goal::Move`).
//!
//! The last move need not touch the marked object: it can push a whole row of items, or take
//! away what holds the heap with the object. So the bound counts moves until *something*
//! happens to the heap. A heap is a set of items that touch each other, directly or through
//! others of the set. While nothing outside touches it, none of its items can move: what
//! pushes, carries or presses an item is in contact with it. Hence:
//!
//! - a heap that would not stay in place without critters may move at once;
//! - otherwise some critter first gets to a place where its push, or its weight, does
//!   something to the heap,
//! - or an item of another heap comes to touch it. That heap had to be set in motion before,
//!   and from then on each move brings the item closer by at most one cell to a side and one
//!   up.
//!
//! So the bound is a shortest path: a critter's way to some heap, then from heap to heap up to
//! the one with the marked object. The second part depends only on the layout. Each layout
//! has a field per critter: its place -> moves needed. Equal fields are stored once.
//!
//! Stuck items count as walls for the critters, and so do the items of the marked object's
//! heap: they stay where they are until the end of the way.
//!
//! The bound drops by at most one per move. If a heap moves, or something new touches it, one
//! move was enough for that before, and items get closer by one. If not, the heap is the same
//! as before and only distances have changed.

use crate::codec::{Codec, hash_bytes};
use crate::level::*;
use crate::physics::{Room, Rules, State};
use crate::stuck::bits;
use hashbrown::HashTable;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The aim is out of reach, or the place is.
const NEVER: u8 = u8::MAX;
/// Fields beyond these bytes, of all critters together, are not stored, but made again each time.
/// The memory guard of a search sees them.
const MOST_BYTES: usize = 2 << 30;
/// Number of a layout whose fields are not stored.
const UNKNOWN: u32 = u32::MAX - 1;

const MOST_ROWS: usize = 1 << 28;
const NONE: u16 = u16::MAX;
/// Owner of a cell that never gets free.
const FIXED: u64 = 1 << 63;

/// The places of one kind of mover, and the ways between them.
struct Ways {
    /// Cell -> number of the place.
    number: Vec<u16>,
    cells: Vec<i32>,
    /// Places one step before others, with the cost of that step.
    before: Vec<(u16, u8)>,
    /// Place -> where its part of `before` starts; one more for the end.
    first: Vec<u32>,
}

impl Ways {
    fn new(rules: &Rules, codec: &Codec, m: usize, pushable: bool) -> Ways {
        let cells = codec.places(m).to_vec();
        let mut number = vec![NONE; rules.walls.len()];
        for (i, &p) in cells.iter().enumerate() {
            number[p as usize] = i as u16;
        }
        // The same steps as for the distances in `estimate`.
        let mut steps = vec![(0, 1, 1), (0, -1, 1)];
        if pushable {
            steps.extend([(-1, 0, 1), (1, 0, 1)]);
        }
        if !rules.is_fish(m) {
            steps[0].2 = 0;
            steps[1].2 = !rules.has_floating() as u8;
            let climbs = |s: Species| s.is_crab() || s == Species::Snail;
            let critters = &rules.movers[..rules.critters];
            if pushable && critters.iter().any(|c| climbs(c.species.unwrap())) {
                steps.extend([(-1, -1, 1), (1, -1, 1)]);
            }
        }
        let mut before = vec![Vec::new(); cells.len()];
        for (i, &p) in cells.iter().enumerate() {
            // A critter partly outside goes on by itself. It does so only where nothing is in
            // its way, so it pushes nothing.
            let free = m < rules.critters && rules.partly_outside(m, p);
            for &(dx, dy, cost) in &steps {
                let q = p + dx + dy * rules.stride;
                match number.get(q as usize) {
                    Some(&to) if to != NONE => {
                        before[to as usize].push((i as u16, if free { 0 } else { cost }))
                    }
                    _ => {}
                }
            }
        }
        let mut first = vec![0];
        for b in &before {
            first.push(first.last().unwrap() + b.len() as u32);
        }
        Ways {
            number,
            cells,
            before: before.concat(),
            first,
        }
    }

    #[inline]
    fn before(&self, place: u16) -> &[(u16, u8)] {
        let p = place as usize;
        &self.before[self.first[p] as usize..self.first[p + 1] as usize]
    }

    #[inline]
    fn at(&self, cell: i32) -> Option<u16> {
        let n = *self.number.get(cell as usize)?;
        (n != NONE).then_some(n)
    }

    /// Lowers `dist` to the cheapest way to one of the places in `todo`, which have their
    /// values already. Leaving a blocked place is possible, entering it is not.
    fn spread(&self, dist: &mut [u8], blocked: &[bool], todo: &mut Queue) {
        while let Some((here, q)) = todo.pop(dist) {
            for &(p, cost) in self.before(q) {
                let d = here.saturating_add(cost).min(NEVER - 1);
                if d < dist[p as usize] && (blocked[p as usize] || !blocked[q as usize]) {
                    dist[p as usize] = d;
                    todo.push(d, p);
                }
            }
        }
    }

    /// Makes all places with a value starting points.
    fn start(&self, dist: &[u8], todo: &mut Queue) {
        for (p, &d) in dist.iter().enumerate().filter(|&(_, &d)| d != NEVER) {
            todo.push(d, p as u16);
        }
    }

    /// Lowers `dist` for those who get to a place in `there` with their next move, and may act
    /// from there in the same move: the value of that place is theirs too.
    fn arrive(&self, there: &mut [u8], dist: &mut [u8], blocked: &[bool], todo: &mut Queue) {
        for (p, &d) in there.iter().enumerate().filter(|&(_, &d)| d != NEVER) {
            todo.push(d, p as u16);
        }
        while let Some((here, q)) = todo.pop(there) {
            dist[q as usize] = dist[q as usize].min(here);
            for &(p, cost) in self.before(q) {
                if blocked[q as usize] && !blocked[p as usize] {
                    continue;
                }
                dist[p as usize] = dist[p as usize].min(here);
                if cost == 0 && here < there[p as usize] {
                    there[p as usize] = here;
                    todo.push(here, p);
                }
            }
        }
    }
}

/// Places in the order of their values.
#[derive(Default)]
struct Queue {
    waiting: Vec<Vec<u16>>,
    /// None below this value.
    next: usize,
    len: usize,
}

impl Queue {
    fn new() -> Queue {
        Queue {
            waiting: vec![Vec::new(); NEVER as usize],
            next: 0,
            len: 0,
        }
    }

    #[inline]
    fn push(&mut self, value: u8, place: u16) {
        self.waiting[value as usize].push(place);
        self.next = self.next.min(value as usize);
        self.len += 1;
    }

    #[inline]
    fn pop(&mut self, dist: &[u8]) -> Option<(u8, u16)> {
        while self.len > 0 {
            let Some(place) = self.waiting[self.next].pop() else {
                self.next += 1;
                continue;
            };
            self.len -= 1;
            // Skip what has got a lower value in the meantime.
            if dist[place as usize] as usize == self.next {
                return Some((self.next as u8, place));
            }
        }
        self.next = 0;
        None
    }
}

const BLOCK: usize = 1 << 12;

/// Different fields of one critter. Whoever has a number may read its field without a lock.
struct Fields {
    /// Bytes of a field.
    size: usize,
    /// No more fields than this.
    most: usize,
    blocks: Box<[OnceLock<Box<[AtomicU8]>>]>,
    /// Numbers by hash, and the hash of each number.
    index: Mutex<(HashTable<u32>, Vec<u64>)>,
}

impl Fields {
    fn new(size: usize, most_bytes: usize) -> Fields {
        let most = most_bytes / (size + 16);
        Fields {
            size,
            most,
            blocks: (0..most.div_ceil(BLOCK)).map(|_| OnceLock::new()).collect(),
            index: Mutex::default(),
        }
    }

    #[inline]
    fn get(&self, number: u32) -> &[AtomicU8] {
        let (block, at) = (number as usize / BLOCK, number as usize % BLOCK * self.size);
        &self.blocks[block].get().unwrap()[at..at + self.size]
    }

    /// The number of a field; `None` if it is new and there is no more room. `used`: bytes taken
    /// by the fields of all critters.
    fn number(&self, field: &[u8], used: &AtomicUsize) -> Option<u32> {
        let hash = hash_bytes(field);
        let same = |&n: &u32| (self.get(n).iter().zip(field)).all(|(a, b)| a.load(Relaxed) == *b);
        let (index, hashes) = &mut *self.index.lock().unwrap();
        if let Some(&n) = index.find(hash, same) {
            return Some(n);
        }
        let n = hashes.len();
        if n == self.most || used.fetch_add(self.size + 16, Relaxed) + self.size + 16 > MOST_BYTES {
            return None;
        }
        self.blocks[n / BLOCK]
            .get_or_init(|| (0..BLOCK * self.size).map(|_| AtomicU8::new(0)).collect());
        for (to, &b) in self.get(n as u32).iter().zip(field) {
            to.store(b, Relaxed);
        }
        hashes.push(hash);
        index.insert_unique(hash, n as u32, |&n| hashes[n as usize]);
        Some(n as u32)
    }
}

/// For each layout, the number of the map for its stuck items and those of the fields.
struct Rows {
    size: usize,
    blocks: Box<[OnceLock<Box<[AtomicU32]>>]>,
    len: AtomicU32,
}

impl Rows {
    #[inline]
    fn get(&self, number: u32) -> &[AtomicU32] {
        let (block, at) = (number as usize / BLOCK, number as usize % BLOCK * self.size);
        &self.blocks[block].get().unwrap()[at..at + self.size]
    }

    /// A number for a new row, never 0; `None` if there is no more room.
    fn push(&self, row: impl Iterator<Item = u32>) -> Option<u32> {
        let n = self.len.fetch_add(1, Relaxed) + 1;
        let block = self.blocks.get(n as usize / BLOCK)?;
        block.get_or_init(|| (0..BLOCK * self.size).map(|_| AtomicU32::new(0)).collect());
        for (to, v) in self.get(n).iter().zip(row) {
            to.store(v, Relaxed);
        }
        Some(n)
    }
}

/// How one critter acts on heaps.
struct Critter {
    fish: bool,
    snail: bool,
    /// Heaviest load it moves to each side: by itself, or pushed by another critter.
    force: i32,
}

pub struct Contact<'a> {
    rules: &'a Rules,
    codec: &'a Codec<'a>,
    critters: Vec<Critter>,
    ways: Vec<Ways>,
    /// For each two kinds of items: place of the second * places of the first + place of the
    /// first -> moves of the first one until they touch.
    between: Vec<OnceLock<Vec<u8>>>,
    kinds: usize,
    /// Of each critter.
    fields: Vec<Fields>,
    used: AtomicUsize,
    rows: Rows,
}

/// The items of a layout, as the bound sees them.
struct Heaps {
    /// Cell -> items there, `FIXED` for walls and stuck items.
    owners: Vec<u64>,
    /// Sets of items that hang together; the first one has the marked object.
    heaps: Vec<u64>,
    /// `loose[force][direction]`: items that such a force could push that way as far as
    /// their heap is concerned.
    loose: [[u64; 4]; 3],
    /// Items in heaps where two items share a cell.
    mixed: u64,
}

impl<'a> Contact<'a> {
    pub fn new(rules: &'a Rules, codec: &'a Codec<'a>) -> Contact<'a> {
        let n = rules.critters;
        let species = |c: usize| rules.movers[c].species.unwrap();
        let push = |c: usize| match species(c) {
            Species::Snail => -1,
            s => s.push(),
        };
        let strongest = (0..n).map(push).max().unwrap_or(-1);
        let snails = (0..n).any(|c| species(c) == Species::Snail);
        let ways: Vec<Ways> = (0..rules.movers.len())
            .map(|m| {
                let pushable = m < n || snails || rules.movers[m].weight.force() <= strongest;
                Ways::new(rules, codec, m, pushable)
            })
            .collect();
        let critters = (0..n)
            .map(|c| {
                let fish = rules.is_fish(c);
                let need = rules.movers[c].weight.force();
                let others = (0..n).filter(|&b| b != c && !fish && push(b) >= need);
                Critter {
                    fish,
                    snail: species(c) == Species::Snail,
                    force: others.map(push).max().unwrap_or(-1).max(push(c)),
                }
            })
            .collect();
        let kinds = (0..rules.movers.len()).map(|m| codec.table_of(m) + 1).max();
        let kinds = kinds.unwrap_or(0);
        let fields = |c: usize| Fields::new(ways[c].cells.len(), MOST_BYTES);
        Contact {
            rules,
            codec,
            critters,
            fields: (0..n).map(fields).collect(),
            used: AtomicUsize::new(0),
            rows: Rows {
                size: 1 + n,
                blocks: (0..MOST_ROWS / BLOCK).map(|_| OnceLock::new()).collect(),
                len: AtomicU32::new(0),
            },
            between: (0..kinds * kinds).map(|_| OnceLock::new()).collect(),
            kinds,
            ways,
        }
    }

    /// A number for the layout of `s`, never 0. `stuck` are the items stuck in it, `map` the
    /// number of the map for them, which is kept too.
    pub fn number(&self, s: &State, stuck: u64, map: u32) -> u32 {
        let made = self.make(s, stuck);
        let mut row = vec![map];
        for (fields, field) in self.fields.iter().zip(&made) {
            match fields.number(field, &self.used) {
                Some(n) => row.push(n),
                None => return UNKNOWN,
            }
        }
        self.rows.push(row.into_iter()).unwrap_or(UNKNOWN)
    }

    /// Fields stored so far for each critter, for statistics.
    pub fn stored(&self) -> Vec<usize> {
        let len = |f: &Fields| f.index.lock().unwrap().1.len();
        self.fields.iter().map(len).collect()
    }

    /// Moves needed from `s`, and the number of the map for the stuck items. No moves: the
    /// marked object can never be moved. `find` gives the stuck items and their map, which is
    /// only needed for layouts whose fields are not stored.
    pub fn of(
        &self,
        s: &State,
        number: u32,
        find: impl FnOnce() -> (u64, u32),
    ) -> (Option<u32>, u32) {
        let critters = bits(s.placed & ((1 << self.rules.critters) - 1));
        // The critter's place in its field.
        let critters = critters.map(|c| (c, self.ways[c].at(s.pos[c]).unwrap() as usize));
        let (least, map) = if number == UNKNOWN {
            let (stuck, map) = find();
            let made = self.make(s, stuck);
            (critters.map(|(c, p)| made[c][p]).min(), map)
        } else {
            let row = self.rows.get(number);
            let field = |c: usize| self.fields[c].get(row[1 + c].load(Relaxed));
            let moves = critters.map(|(c, p)| field(c)[p].load(Relaxed));
            (moves.min(), row[0].load(Relaxed))
        };
        (least.filter(|&n| n != NEVER).map(|n| n as u32), map)
    }

    fn between(&self, a: usize, b: usize) -> &[u8] {
        let index = self.codec.table_of(a) * self.kinds + self.codec.table_of(b);
        self.between[index].get_or_init(|| {
            let (rules, ways) = (self.rules, &self.ways[a]);
            let n = ways.cells.len();
            let free = vec![false; n];
            // Places of `a`, relative to `b`, where they touch or overlap.
            let mut near = Vec::new();
            for &y in &rules.movers[b].cells {
                for &x in &rules.movers[a].cells {
                    let over = y - x;
                    near.extend([over, over - 1, over + 1, over - rules.stride]);
                    near.push(over + rules.stride);
                }
            }
            near.sort_unstable();
            near.dedup();
            let mut out = vec![NEVER; n * self.ways[b].cells.len()];
            let mut todo = Queue::new();
            for (row, &at) in out.chunks_mut(n).zip(&self.ways[b].cells) {
                for p in near.iter().filter_map(|&d| ways.at(at + d)) {
                    row[p as usize] = 0;
                    todo.push(0, p);
                }
                ways.spread(row, &free, &mut todo);
            }
            out
        })
    }

    /// The fields of all critters: place -> moves needed.
    fn make(&self, s: &State, stuck: u64) -> Vec<Vec<u8>> {
        let rules = self.rules;
        let places = self.ways[..rules.critters].iter();
        let mut out: Vec<_> = places.map(|w| vec![NEVER; w.cells.len()]).collect();
        let Some(h) = self.heaps(s, stuck) else {
            return out;
        };
        // Moves from the moment a heap is set in motion until the first one is.
        let after = self.after(s, &h);
        // Without critters these would fall or rise, so somebody holds them now.
        let held = Room::new(rules).unsupported(s);
        let at_once = (h.heaps.iter().zip(&after))
            .filter(|&(heap, &a)| heap & held != 0 && a != NEVER)
            .map(|(_, &a)| a.saturating_add(1).min(NEVER - 1))
            .min()
            .unwrap_or(NEVER);
        let mut value = [NEVER; 64];
        for (&heap, &a) in h.heaps.iter().zip(&after).filter(|&(_, &a)| a != NEVER) {
            for m in bits(heap) {
                value[m] = a.saturating_add(1).min(NEVER - 1);
            }
        }
        thread_local! {
            static TODO: RefCell<Queue> = RefCell::new(Queue::new());
        }
        let mut todo = TODO.take();
        for (c, critter) in self.critters.iter().enumerate() {
            let ways = &self.ways[c];
            let n = ways.cells.len();
            let part = &mut out[c][..];
            let mut blocked = vec![false; n];
            // Until something happens to the first heap, it is in everybody's way.
            self.block(s, c, stuck | h.heaps[0], |p| blocked[p] = true);
            // Where others than fish have to get to.
            let mut there = vec![NEVER; n];
            for (p, &pos) in ways.cells.iter().enumerate() {
                let acting = self.acting(&h, c, pos);
                if acting == 0 {
                    continue;
                }
                let least = bits(acting).map(|m| value[m]).min().unwrap();
                // A fish pushes what it touched before the move.
                if critter.fish {
                    part[p] = least;
                } else {
                    there[p] = least;
                }
            }
            // Items can sink into a critter. That takes a move of the item, so such a place
            // says nothing about those around.
            self.block(s, c, h.heaps[0], |p| part[p] = 1);
            ways.arrive(&mut there, part, &blocked, &mut todo);
            ways.start(part, &mut todo);
            ways.spread(part, &blocked, &mut todo);
            for a in part.iter_mut() {
                *a = (*a).min(at_once);
            }
            for (&heap, _) in h
                .heaps
                .iter()
                .zip(&after)
                .skip(1)
                .filter(|&(_, &a)| a != NEVER)
            {
                let value = value[heap.trailing_zeros() as usize];
                self.block(s, c, heap, |p| part[p] = part[p].min(value));
            }
        }
        TODO.set(todo);
        out
    }

    /// The places where critter `c` would cover a cell of one of the items `whose`.
    fn block(&self, s: &State, c: usize, whose: u64, mut mark: impl FnMut(usize)) {
        for m in bits(whose) {
            for &y in &self.rules.movers[m].cells {
                for &x in &self.rules.movers[c].cells {
                    if let Some(p) = self.ways[c].at(s.pos[m] + y - x) {
                        mark(p as usize);
                    }
                }
            }
        }
    }

    /// Items whose heaps feel critter `c` at `pos`, if nothing but the heap and the walls is
    /// in the way.
    fn acting(&self, h: &Heaps, c: usize, pos: i32) -> u64 {
        let critter = &self.critters[c];
        let mover = &self.rules.movers[c];
        let mut out = 0;
        for d in Dir::ALL {
            let ahead = mover.front[d as usize].iter();
            let ahead = ahead.fold(0, |set, x| set | h.owners[(pos + x) as usize]);
            if ahead & !FIXED == 0 {
                continue;
            }
            if critter.snail {
                out |= ahead & !FIXED;
                continue;
            }
            out |= ahead & h.mixed;
            // A crab is also carried up, and presses down, together with what lies on it.
            let force = match d {
                Dir::Up | Dir::Down if !critter.fish => 2,
                _ => critter.force,
            };
            if force < 0 || ahead & FIXED != 0 {
                continue;
            }
            let held = ahead & !h.loose[force as usize][d as usize];
            for &heap in &h.heaps {
                if ahead & heap != 0 && held & heap == 0 {
                    out |= ahead & heap;
                }
            }
        }
        out
    }

    fn heaps(&self, s: &State, stuck: u64) -> Option<Heaps> {
        let rules = self.rules;
        let critters = (1u64 << rules.critters) - 1;
        let items = s.placed & !critters;
        let marked = bits(items).find(|&m| rules.is_goal(m))?;
        if stuck >> marked & 1 != 0 {
            return None;
        }
        let mut owners: Vec<u64> = (rules.walls.iter())
            .map(|&w| if w == 0 { 0 } else { FIXED })
            .collect();
        let mut shared = 0;
        for m in bits(items) {
            let owner = if stuck >> m & 1 != 0 { FIXED } else { 1 << m };
            for &x in &rules.movers[m].cells {
                let cell = &mut owners[(s.pos[m] + x) as usize];
                if *cell != 0 {
                    shared |= (*cell | owner) & !FIXED;
                }
                *cell |= owner;
            }
        }
        let free = items & !stuck;
        // What each item touches in each direction.
        let mut touch = [[0u64; 4]; 64];
        let mut any = [0u64; 64];
        for m in bits(free) {
            for d in Dir::ALL {
                let ahead = rules.movers[m].front[d as usize].iter();
                let ahead = ahead.fold(0, |set, x| set | owners[(s.pos[m] + x) as usize]);
                touch[m][d as usize] = ahead;
                any[m] |= ahead;
            }
            let own = rules.movers[m].cells.iter();
            any[m] |= own.fold(0, |set, x| set | owners[(s.pos[m] + x) as usize]);
        }
        let mut heaps = Vec::new();
        let mut left = free;
        let mut next = marked;
        while left != 0 {
            let mut heap = 1u64 << next;
            loop {
                let more = bits(heap).fold(heap, |set, m| set | any[m]) & free;
                if more == heap {
                    break;
                }
                heap = more;
            }
            heaps.push(heap);
            left &= !heap;
            next = left.trailing_zeros() as usize;
        }
        let mixed = heaps.iter().filter(|&&heap| heap & shared != 0);
        let mixed = mixed.fold(0, |set, heap| set | heap);
        let loose = [0, 1, 2].map(|force| {
            let light = bits(free).filter(|&m| rules.movers[m].weight.force() <= force);
            let light = light.fold(0u64, |set, m| set | 1 << m);
            Dir::ALL.map(|d| {
                let mut loose = light;
                loop {
                    let fine = bits(loose).filter(|&m| touch[m][d as usize] & !loose == 0);
                    let less = fine.fold(0, |set, m| set | 1 << m);
                    if less == loose {
                        return loose;
                    }
                    loose = less;
                }
            })
        });
        Some(Heaps {
            owners,
            heaps,
            loose,
            mixed,
        })
    }

    /// Heap -> least number of moves between the one that sets it in motion and the one that
    /// sets the first heap in motion.
    fn after(&self, s: &State, h: &Heaps) -> Vec<u8> {
        let n = h.heaps.len();
        let mut out = vec![NEVER; n];
        let mut open: Vec<usize> = (0..n).collect();
        out[0] = 0;
        while let Some(at) = (0..open.len()).min_by_key(|&i| out[open[i]]) {
            let to = open.swap_remove(at);
            let here = out[to];
            if here == NEVER {
                break;
            }
            for &from in &open {
                let mut least = NEVER;
                for m in bits(h.heaps[from]) {
                    let ways = &self.ways[m];
                    let Some(start) = ways.at(s.pos[m]) else {
                        continue;
                    };
                    for k in bits(h.heaps[to]) {
                        if let Some(there) = self.ways[k].at(s.pos[k]) {
                            let row = there as usize * ways.cells.len();
                            least = least.min(self.between(m, k)[row + start as usize]);
                        }
                    }
                }
                if least != NEVER {
                    let moves = here.saturating_add(least.saturating_sub(1));
                    out[from] = out[from].min(moves.min(NEVER - 1));
                }
            }
        }
        out
    }
}
