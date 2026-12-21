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

pub struct StuckItems {
    /// Items that some critter of the room can push.
    pushable: u64,
    floating: u64,
    /// A snail takes along the item it sits on.
    snails: bool,
    items: u64,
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
        }
    }

    /// The set of stuck items.
    pub fn find(&self, rules: &Rules, s: &State) -> u64 {
        thread_local! {
            static GRID: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        }
        GRID.with_borrow_mut(|grid| {
            // 0 free, WALL, else 1 + number of an item taken for stuck.
            grid.clear();
            grid.extend(rules.walls.iter().map(|&w| if w == 0 { 0 } else { WALL }));
            let mut stuck = s.placed & self.items;
            let paint = |grid: &mut Vec<u8>, m: usize, value: u8| {
                for &c in &rules.movers[m].cells {
                    grid[(s.pos[m] + c) as usize] = value;
                }
            };
            for m in bits(stuck) {
                paint(grid, m, m as u8 + 1);
            }
            loop {
                let mut moves = 0;
                for d in Dir::ALL {
                    moves |= self.can_shift(rules, grid, s, stuck, d);
                }
                if moves == 0 {
                    return stuck;
                }
                stuck &= !moves;
                for m in bits(moves) {
                    paint(grid, m, 0);
                }
            }
        })
    }

    /// Items of `stuck` that something could shift in direction `d`, pushing others of them
    /// along.
    fn can_shift(&self, rules: &Rules, grid: &[u8], s: &State, stuck: u64, d: Dir) -> u64 {
        let side = |m: usize, d: Dir| {
            let cells = rules.movers[m].front[d as usize].iter();
            cells.map(move |c| grid[(s.pos[m] + c) as usize])
        };
        // Those not held by a wall somewhere ahead.
        let mut loose = match d {
            Dir::Down => stuck,
            // Ice under it may lift anything.
            Dir::Up if self.floating != 0 => stuck,
            _ => stuck & (self.pushable | if self.snails { !0 } else { 0 }),
        };
        loop {
            let before = loose;
            for m in bits(before) {
                if side(m, d).any(|c| c == WALL || c != 0 && loose >> (c - 1) & 1 == 0) {
                    loose &= !(1 << m);
                }
            }
            if loose == before {
                break;
            }
        }
        if d == Dir::Down {
            return loose;
        }
        // Those with room for something that pushes, or that rise by themselves.
        let mut moves = 0;
        for m in bits(loose) {
            let begins = side(m, d.opposite()).any(|c| c == 0)
                || d == Dir::Up && self.floating >> m & 1 != 0
                || self.snails && Dir::ALL.iter().any(|&e| side(m, e).any(|c| c == 0));
            moves |= (begins as u64) << m;
        }
        // And all that these push.
        loop {
            let before = moves;
            for m in bits(before) {
                for c in side(m, d).filter(|&c| c != 0) {
                    moves |= 1 << (c - 1);
                }
            }
            if moves == before {
                return moves;
            }
        }
    }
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
