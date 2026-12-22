//! Items that can never move again, whatever the critters do. They are walls from then on.
//!
//! All items are taken for stuck at first. Then come those that could be shifted if there were
//! nothing but walls and items still taken for stuck, alone or pushing others of them along.
//! They are not stuck, and that goes on until nothing changes. A shift down needs only free
//! cells. To a side or up, something has to push: it needs a place next to the item, and some
//! critter of the room must be strong enough.

use crate::level::{Dir, Species, Weight};
use crate::physics::{Rules, State};
use std::cell::RefCell;

const WALL: u8 = u8::MAX;
const WALL_BIT: u64 = 1 << 63;

pub struct StuckItems {
    /// Items that some critter of the room can push.
    pushable: u64,
    floating: u64,
    /// A snail takes along the item it sits on.
    snails: bool,
    items: u64,
    /// The room without items: 0 free, WALL.
    walls: Vec<u8>,
}

impl StuckItems {
    pub fn new(rules: &Rules) -> StuckItems {
        let critters = &rules.movers[..rules.critters];
        let species = || critters.iter().map(|c| c.species.unwrap());
        let force = species()
            .filter(|s| *s != Species::Snail)
            .map(Species::push)
            .max()
            .unwrap_or(-1);
        let set = |keep: &dyn Fn(Weight) -> bool| {
            (rules.critters..rules.movers.len())
                .filter(|&m| keep(rules.movers[m].weight))
                .fold(0u64, |s, m| s | 1 << m)
        };
        StuckItems {
            pushable: set(&|w| force >= w.force()),
            floating: set(&|w| w == Weight::Floating),
            snails: species().any(|s| s == Species::Snail),
            items: set(&|_| true),
            walls: (rules.walls.iter())
                .map(|&w| if w == 0 { 0 } else { WALL })
                .collect(),
        }
    }

    /// Takes nothing for stuck.
    pub fn none() -> StuckItems {
        StuckItems {
            pushable: 0,
            floating: 0,
            snails: false,
            items: 0,
            walls: Vec::new(),
        }
    }

    /// The set of stuck items.
    pub fn find(&self, rules: &Rules, s: &State) -> u64 {
        thread_local! {
            static GRID: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        }
        let mut stuck = s.placed & self.items;
        if stuck == 0 {
            return 0;
        }
        let mut near = Near {
            ahead: [[0; 4]; 64],
            open: [0; 4],
        };
        GRID.with_borrow_mut(|grid| {
            // 0 free, WALL, else 1 + number of an item.
            grid.clear();
            grid.extend_from_slice(&self.walls);
            for m in bits(stuck) {
                for &c in &rules.movers[m].cells {
                    grid[(s.pos[m] + c) as usize] = m as u8 + 1;
                }
            }
            for m in bits(stuck) {
                for (d, front) in rules.movers[m].front.iter().enumerate() {
                    for &c in front {
                        match grid[(s.pos[m] + c) as usize] {
                            0 => near.open[d] |= 1 << m,
                            WALL => near.ahead[m][d] |= WALL_BIT,
                            i => near.ahead[m][d] |= 1 << (i - 1),
                        }
                    }
                }
            }
        });
        loop {
            let mut moves = 0;
            for d in Dir::ALL {
                moves |= self.can_shift(&near, stuck, d);
            }
            if moves == 0 {
                return stuck;
            }
            stuck &= !moves;
            // Their cells count as free from now on.
            for m in bits(stuck) {
                for d in 0..4 {
                    near.open[d] |= ((near.ahead[m][d] & moves != 0) as u64) << m;
                }
            }
        }
    }

    /// Items of `stuck` that something could shift in direction `d`, pushing others of them
    /// along.
    fn can_shift(&self, near: &Near, stuck: u64, d: Dir) -> u64 {
        // Those not held by a wall somewhere ahead.
        let mut loose = match d {
            Dir::Down => stuck,
            // Ice under it may lift anything.
            Dir::Up if self.floating != 0 => stuck,
            _ => stuck & (self.pushable | if self.snails { !0 } else { 0 }),
        };
        let d = d as usize;
        loop {
            let before = loose;
            for m in bits(before) {
                if near.ahead[m][d] & (WALL_BIT | stuck & !loose) != 0 {
                    loose &= !(1 << m);
                }
            }
            if loose == before {
                break;
            }
        }
        if d == Dir::Down as usize {
            return loose;
        }
        // Those with room for something that pushes, or that rise by themselves.
        let [left, right, up, down] = near.open;
        let mut begins = near.open[Dir::ALL[d].opposite() as usize];
        if d == Dir::Up as usize {
            begins |= self.floating;
        }
        if self.snails {
            begins |= left | right | up | down;
        }
        let mut moves = loose & begins;
        // And all that these push.
        let mut todo = moves;
        while todo != 0 {
            let m = todo.trailing_zeros() as usize;
            todo &= todo - 1;
            let new = near.ahead[m][d] & stuck & !moves;
            moves |= new;
            todo |= new;
        }
        moves
    }
}

/// What is next to the items.
struct Near {
    /// Item -> direction -> items there, and walls as `WALL_BIT`.
    ahead: [[u64; 4]; 64],
    /// Direction -> items with a free cell there.
    open: [u64; 4],
}

/// The numbers of the bits set.
pub fn bits(mut set: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if set == 0 {
            return None;
        }
        let i = set.trailing_zeros() as usize;
        set &= set - 1;
        Some(i)
    })
}
