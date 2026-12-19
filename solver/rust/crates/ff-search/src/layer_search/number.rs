//! States as single integers for the layer search (solver/docs/050):
//! `layout id * fish space + fish number`.
//!
//! The items' part is interned in a [`LayoutTable`], as in the A* key
//! ([`SolverKey`](crate::solver_key::SolverKey)), so ids count up with the layouts
//! found. The fish part is a number without gaps: one digit per fish for the places
//! it can ever be at, and in the lowest bits, one per fish, the ways they face. So
//! states that differ only by turns have numbers that differ only in those bits. A
//! fish that is gone faces one way only, as it never moves again. Dead fish have no
//! numbers, so every fish has to be one that must stay alive. Digits and positions
//! come from [`StateKeyCodec`], whose panic on a place outside its tables holds here
//! too.

use std::collections::HashMap;

use ff_physics::{GoalKind, Level, ModelState};

use crate::layout_table::LayoutTable;
use crate::state_key_codec::StateKeyCodec;

const IS_LEFT: u8 = 1;
const IS_ALIVE: u8 = 2;
const IS_LOST: u8 = 8;
const NO_PART: u64 = u64::MAX;
/// Layout ids are `u32`.
const LAYOUTS: u64 = 1 << 32;
/// The argument for leaving out states that differ only by turns (solver/docs/051)
/// counts on no more. Only windoze has more.
const MOST_FISH: usize = 2;

struct Fish {
    model: usize,
    /// The slot in the key's model set.
    slot: usize,
    /// What one step of this fish's digit is worth in the state's number.
    weight: u64,
    /// The codec's field value -> this fish's part of the number, or `NO_PART`.
    part_of: Box<[u64]>,
    /// Digit -> x, y and the key's flags byte, facing right.
    place_of: Box<[(i16, i16, u8)]>,
}

pub struct StateNumber {
    items: StateKeyCodec,
    layouts: LayoutTable,
    codec: StateKeyCodec,
    fish: Vec<Fish>,
    /// Arrangements of the fish for one layout.
    fish_space: u64,
}

impl StateNumber {
    /// An error if the numbers of this level do not fit into `bits` bits.
    pub fn new(level: &Level, mobile: &[usize], merge_identical_items: bool, bits: u32) -> Result<StateNumber, String> {
        let (fish, item): (Vec<usize>, Vec<usize>) = (0..mobile.len()).partition(|&n| level.models[mobile[n]].is_alive);
        let models = |slots: &[usize]| -> Vec<usize> { slots.iter().map(|&n| mobile[n]).collect() };
        let mut items = StateKeyCodec::subset(level, &models(&item), mobile, &item);
        items.set_canonical(merge_identical_items);
        let codec = StateKeyCodec::subset(level, &models(&fish), mobile, &fish);
        let must_live = |&slot: &usize| matches!(level.models[mobile[slot]].goal, GoalKind::Escape | GoalKind::Alive);
        if fish.len() > MOST_FISH || !fish.iter().all(must_live) {
            return Err(format!(
                "{}: the layer search takes at most {MOST_FISH} fish, all of which must stay alive",
                level.name
            ));
        }

        let mut fish_space = 1u64 << fish.len();
        let fish: Vec<Fish> = fish
            .iter()
            .enumerate()
            .map(|(f, &slot)| {
                let weight = fish_space;
                let mut place_of = Vec::new();
                let mut digits = HashMap::new();
                let part_of = (0..codec.slot_values(f))
                    .map(|field| {
                        let (x, y, flags) = codec.slot_state(f, field);
                        if flags & IS_ALIVE == 0 {
                            return NO_PART;
                        }

                        let place = (x, y, flags & !IS_LEFT);
                        let digit = *digits.entry(place).or_insert_with(|| {
                            place_of.push(place);
                            place_of.len() as u64 - 1
                        });
                        let left = flags & IS_LEFT != 0 && flags & IS_LOST == 0;
                        digit * weight + (u64::from(left) << f)
                    })
                    .collect();
                fish_space = fish_space.saturating_mul(place_of.len() as u64);
                Fish { model: mobile[slot], slot, weight, part_of, place_of: place_of.into() }
            })
            .collect();
        if fish_space > (1 << bits) / LAYOUTS {
            return Err(format!("{}: too many fish positions for the layer search", level.name));
        }

        let layouts = LayoutTable::new(items.compact_size());
        Ok(StateNumber { items, layouts, codec, fish, fish_space })
    }

    /// Every number is below this.
    pub fn space(&self) -> u64 {
        LAYOUTS * self.fish_space
    }

    pub fn fish_space(&self) -> u64 {
        self.fish_space
    }

    /// How many of the lowest bits only tell how the fish face.
    pub fn facing_bits(&self) -> u32 {
        self.fish.len() as u32
    }

    /// Distinct item layouts so far.
    pub fn layouts(&self) -> u64 {
        self.layouts.len() as u64
    }

    pub fn memory_bytes(&self) -> u64 {
        self.layouts.memory_bytes() as u64
    }

    /// The index of `model` among the fish of the key, for [`step`](Self::step).
    pub fn fish_of(&self, model: usize) -> Option<usize> {
        self.fish.iter().position(|f| f.model == model)
    }

    /// The number of the state in a room (`Room::models`).
    pub fn encode(&self, models: &[ModelState], scratch: &mut Vec<u8>) -> u64 {
        scratch.resize(self.items.compact_size(), 0);
        self.items.encode_models(models, scratch);
        let fish: u64 = (0..self.fish.len()).map(|f| self.part(f, &models[self.fish[f].model])).sum();
        u64::from(self.layouts.intern(scratch)) * self.fish_space + fish
    }

    /// The number after a move that changed fish `f` alone, from `before` to `after`.
    #[inline]
    pub fn step(&self, number: u64, f: usize, before: &ModelState, after: &ModelState) -> u64 {
        number + self.part(f, after) - self.part(f, before)
    }

    /// A fish's part of a number: its digit times its weight, and the way it faces.
    #[inline]
    fn part(&self, f: usize, state: &ModelState) -> u64 {
        let part = self.fish[f].part_of[self.codec.slot_field(f, state) as usize];
        assert!(part != NO_PART, "layer search: a room with a dead fish was to be stored");
        part
    }

    /// Writes the state into a wide key (`Room::write_state_key_for`). `layout` is the
    /// layout whose items the key holds already; they are written only if they differ.
    #[inline]
    pub fn decode(&self, number: u64, wide: &mut [u8], layout: &mut Option<u32>) {
        let id = (number / self.fish_space) as u32;
        if *layout != Some(id) {
            self.items.decode(self.layouts.get(id), wide);
            *layout = Some(id);
        }

        let rest = number % self.fish_space;
        for (f, fish) in self.fish.iter().enumerate() {
            let (x, y, flags) = fish.place_of[(rest / fish.weight) as usize % fish.place_of.len()];
            let record = &mut wide[fish.slot * 5..fish.slot * 5 + 5];
            record[..2].copy_from_slice(&x.to_le_bytes());
            record[2..4].copy_from_slice(&y.to_le_bytes());
            record[4] = flags | (rest >> f) as u8 & IS_LEFT;
        }
    }
}
