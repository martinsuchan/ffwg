//! The A* store's key (solver/docs/047): by default the item layout's id in a
//! shared [`LayoutTable`] followed by the fish's compact slots; `Plain` is
//! the whole compact key (`StateKeyCodec`), as before.
//!
//! Two states get equal keys exactly when their compact keys are equal: the
//! layout part is interned (equal layouts, equal ids), the fish part is the
//! same codec's slots. So the store merges the same states, and every count
//! stays what it was.

use std::sync::Arc;

use ff_physics::{Level, ModelState};

use crate::layout_table::LayoutTable;
use crate::state_key_codec::StateKeyCodec;

#[derive(Clone)]
// One per solver: its size does not matter, an indirection on the hot path would.
#[allow(clippy::large_enum_variant)]
pub enum SolverKey {
    Plain(StateKeyCodec),
    Split(SplitKey),
}

#[derive(Clone, Copy)]
enum Part {
    Item,
    /// The fish codec's slot.
    Fish(usize),
}

#[derive(Clone)]
pub struct SplitKey {
    items: StateKeyCodec,
    fish: StateKeyCodec,
    table: Arc<LayoutTable>,
    /// Per slot of the key's model set.
    part: Vec<Part>,
    item_size: usize,
    key_size: usize,
}

/// Bytes of the layout id at the front of a split key.
const ID: usize = 4;

impl SolverKey {
    /// The split key when `split` and the level has both items and fish to
    /// split, else the plain one.
    pub fn new(level: &Level, mobile: &[usize], split: bool) -> SolverKey {
        let fish: Vec<usize> = (0..mobile.len()).filter(|&n| level.models[mobile[n]].is_alive).collect();
        let items: Vec<usize> = (0..mobile.len()).filter(|&n| !level.models[mobile[n]].is_alive).collect();
        if !split || fish.is_empty() || items.is_empty() {
            return SolverKey::Plain(StateKeyCodec::new(level, mobile));
        }

        let models = |slots: &[usize]| -> Vec<usize> { slots.iter().map(|&n| mobile[n]).collect() };
        let item_codec = StateKeyCodec::subset(level, &models(&items), mobile, &items);
        let fish_codec = StateKeyCodec::subset(level, &models(&fish), mobile, &fish);
        let mut part = vec![Part::Item; mobile.len()];
        for (f, &n) in fish.iter().enumerate() {
            part[n] = Part::Fish(f);
        }

        let item_size = item_codec.compact_size();
        let key_size = ID + fish_codec.compact_size();
        SolverKey::Split(SplitKey {
            table: Arc::new(LayoutTable::new(item_size)),
            items: item_codec,
            fish: fish_codec,
            part,
            item_size,
            key_size,
        })
    }

    pub fn compact_size(&self) -> usize {
        match self {
            SolverKey::Plain(c) => c.compact_size(),
            SolverKey::Split(s) => s.key_size,
        }
    }

    pub fn set_canonical(&mut self, canonical: bool) {
        match self {
            SolverKey::Plain(c) => c.set_canonical(canonical),
            SolverKey::Split(s) => s.items.set_canonical(canonical),
        }
    }

    pub fn has_symmetry(&self) -> bool {
        match self {
            SolverKey::Plain(c) => c.has_symmetry(),
            SolverKey::Split(s) => s.items.has_symmetry(),
        }
    }

    /// Bytes held beside the store: the layout table.
    pub fn memory_bytes(&self) -> i64 {
        match self {
            SolverKey::Plain(_) => 0,
            SolverKey::Split(s) => s.table.memory_bytes(),
        }
    }

    /// What the layouts interned so far take, counted per layout (its record
    /// and two index slots) rather than by capacity, which a clear keeps: the
    /// window search's memory limit charges a window only what it added.
    pub fn layout_bytes(&self) -> i64 {
        match self {
            SolverKey::Plain(_) => 0,
            SolverKey::Split(s) => s.table.len() as i64 * (s.item_size as i64 + 8),
        }
    }

    /// Distinct item layouts so far (0 for the plain key).
    pub fn layouts(&self) -> usize {
        match self {
            SolverKey::Plain(_) => 0,
            SolverKey::Split(s) => s.table.len(),
        }
    }

    /// Forgets the layouts (a new solve).
    pub fn clear(&mut self) {
        if let SolverKey::Split(s) = self {
            match Arc::get_mut(&mut s.table) {
                Some(table) => table.clear(),
                None => s.table = Arc::new(LayoutTable::new(s.item_size)),
            }
        }
    }

    /// The key of the wide key `wide` (`Room::write_state_key_for`).
    pub fn encode(&self, wide: &[u8], key: &mut [u8]) {
        match self {
            SolverKey::Plain(c) => c.encode(wide, key),
            SolverKey::Split(s) => {
                let id = s.with_scratch(|layout| {
                    s.items.encode(wide, layout);
                    s.table.intern(layout)
                });
                key[..ID].copy_from_slice(&id.to_le_bytes());
                s.fish.encode(wide, &mut key[ID..]);
            }
        }
    }

    /// The key straight from a room's model states.
    pub fn encode_models(&self, models: &[ModelState], key: &mut [u8]) {
        match self {
            SolverKey::Plain(c) => c.encode_models(models, key),
            SolverKey::Split(s) => {
                let id = s.with_scratch(|layout| {
                    s.items.encode_models(models, layout);
                    s.table.intern(layout)
                });
                key[..ID].copy_from_slice(&id.to_le_bytes());
                s.fish.encode_models(models, &mut key[ID..]);
            }
        }
    }

    /// `StateKeyCodec::patch_model` for slot `n` of the key's model set: false
    /// (nothing written) when it cannot patch, and the caller encodes.
    pub fn patch_model(&self, models: &[ModelState], n: usize, key: &mut [u8]) -> bool {
        match self {
            SolverKey::Plain(c) => c.patch_model(models, n, key),
            SolverKey::Split(s) => match s.part[n] {
                Part::Item => false,
                Part::Fish(f) => s.fish.patch_model(models, f, &mut key[ID..]),
            },
        }
    }

    /// Back to the wide key.
    pub fn decode(&self, key: &[u8], wide: &mut [u8]) {
        match self {
            SolverKey::Plain(c) => c.decode(key, wide),
            SolverKey::Split(s) => {
                let id = u32::from_le_bytes(key[..ID].try_into().expect("four bytes"));
                s.items.decode(s.table.get(id), wide);
                s.fish.decode(&key[ID..], wide);
            }
        }
    }
}

impl SplitKey {
    /// Runs `f` on a zeroed buffer of at least the layout's size.
    #[inline(always)]
    fn with_scratch<R>(&self, f: impl FnOnce(&mut [u8]) -> R) -> R {
        if self.item_size <= 128 { f(&mut [0u8; 128][..self.item_size]) } else { f(&mut vec![0u8; self.item_size]) }
    }
}
