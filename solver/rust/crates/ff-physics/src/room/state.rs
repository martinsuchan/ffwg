//! Port of `Room.State.cs`: save/restore and the canonical state key - the
//! primitives a search needs on top of the simulation. Two facts make both
//! cheap:
//!
//!  - The grid is DERIVED, never authoritative. reset() already rebuilds it by
//!    clearing and re-masking every model, so a snapshot only has to hold the
//!    model states (~300 bytes on a typical level) rather than the grid too
//!    (another ~2.5 KB), and restoring re-stamps it.
//!  - A SETTLED state has no in-flight bookkeeping. After settle_all() the
//!    round pipeline has cleared Dir, Pushing, LastFall and every ReadyTo*
//!    flag, and Weight is back to its declared value (changeGoingOut's
//!    transient Fixed always resolves inside the settle). So the key is just
//!    position, facing and the alive/out flags.

use super::Room;
use crate::enums::{Action, Dir, Weight};
use crate::model_state::ModelState;

/// A saved room position. Reusable: a search allocates one per depth level and
/// keeps refilling it ([`Room::capture_to`]), so exploring costs no allocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomSnapshot {
    models: Box<[ModelState]>,
    step_count: i32,
}

impl RoomSnapshot {
    /// A snapshot sized for `room`, holding its current position.
    pub fn new(room: &Room) -> RoomSnapshot {
        let mut snapshot =
            RoomSnapshot { models: vec![ModelState::default(); room.slot_count()].into_boxed_slice(), step_count: 0 };
        room.capture_to(&mut snapshot);
        snapshot
    }

    /// Every slot's saved state (C# internal `Models`), the border included.
    #[doc(hidden)]
    pub fn models(&self) -> &[ModelState] {
        &self.models
    }

    /// The saved step count (C# internal `StepCount`).
    #[doc(hidden)]
    pub fn step_count(&self) -> i32 {
        self.step_count
    }
}

/// A model's state as the level file declares it.
pub(crate) fn declared_state(def: &crate::model_state::ModelDef) -> ModelState {
    ModelState {
        x: def.x,
        y: def.y,
        weight: def.weight,
        is_alive: def.is_alive,
        is_left: def.is_left,
        out_dir: def.out_dir,
        out_capacity: def.out_capacity,
        dir: Dir::No,
        touch_dir: Dir::No,
        ..ModelState::default()
    }
}

impl Room {
    /// Model slots, the border included (C# internal `SlotCount`).
    #[doc(hidden)]
    #[inline(always)]
    pub fn slot_count(&self) -> usize {
        self.models.len()
    }

    /// Saves the current position into a reusable snapshot.
    pub fn capture_to(&self, snapshot: &mut RoomSnapshot) {
        snapshot.models.copy_from_slice(&self.models);
        snapshot.step_count = self.step_count;
    }

    pub fn capture(&self) -> RoomSnapshot {
        RoomSnapshot::new(self)
    }

    /// Restores a saved position, rebuilding the grid from it. The snapshot must
    /// come from a room built on the same [`crate::Level`].
    pub fn restore_from(&mut self, snapshot: &RoomSnapshot) {
        self.models.copy_from_slice(&snapshot.models);
        self.step_count = snapshot.step_count;
        self.last_action = Action::No;
        self.last_impact = Weight::None;
        self.last_dead_count = 0;

        self.field.fill(Room::EMPTY as i16);
        for i in 0..self.model_count() {
            // A model that has left the room sits at (-1000,-1000), where every
            // write falls out of bounds and is dropped - so this needs no
            // special case for it.
            self.mask(i);
        }
    }

    // ---------------------------------------------------------- state key --

    /// Bytes [`Room::write_state_key`] needs. Constant for a level.
    pub fn state_key_size(&self) -> usize {
        self.level.mutable_models.len() * 5
    }

    /// Writes the canonical key for the current (settled) state. Two rooms with
    /// equal keys are interchangeable: any move string valid from one is valid
    /// from the other and produces the same result. That is what makes it sound
    /// to splice one path segment out for another.
    ///
    /// Only [`crate::Level::mutable_models`] contribute - a model that is not
    /// alive, cannot be pushed and has no goal to leave by can never change, so
    /// including it would just cost bytes.
    ///
    /// TouchDir is deliberately excluded: set_touched() records it even on a
    /// REJECTED move, so two otherwise-identical states can differ in it. It is
    /// write-only as far as physics goes (the next round's occupy_new_pos
    /// clears it) and exists only for levels that read it from Lua - see
    /// docs/033.
    pub fn write_state_key(&self, destination: &mut [u8]) {
        self.write_state_key_for(destination, &self.level.mutable_models);
    }

    /// As [`Room::write_state_key`], but over an explicit model set - a search
    /// that has proven more models immobile than the type rules can (see
    /// ff-search's LevelReduction) passes the smaller set here, which is what
    /// shrinks its state space.
    ///
    /// Layout, 5 bytes per model in `models` order: x (i16 LE), y (i16 LE),
    /// flags = is_left | is_alive<<1 | is_out<<2 | is_lost<<3 | busy<<4 |
    /// (out_capacity & 3)<<5.
    pub fn write_state_key_for(&self, destination: &mut [u8], models: &[usize]) {
        for (n, &index) in models.iter().enumerate() {
            let m = &self.models[index];
            let offset = n * 5;
            // Two bytes each: positions go negative while a model crosses the
            // border, and -1000/-1000 once it has left, so a plain cell index
            // won't do. Everything stays well inside 16 bits.
            destination[offset] = m.x as u8;
            destination[offset + 1] = (m.x >> 8) as u8;
            destination[offset + 2] = m.y as u8;
            destination[offset + 3] = (m.y >> 8) as u8;
            destination[offset + 4] = m.key_flags();
        }
    }

    /// Rebuilds the room from a state key alone, without a snapshot.
    ///
    /// This works because for a **settled, still-solvable** state the key is
    /// not a digest - it is the whole state. Everything else is either constant
    /// (shape, power, goal), derived (Weight follows IsLost and the plug
    /// capacity; the grid is re-stamped) or provably zero: the round pipeline
    /// clears Dir/Pushing/LastFall/ReadyTo* on settling, no model is ever left
    /// half-way through the border once fresh, and DeathRoundsLeft is only ever
    /// non-zero for a corpse - which makes the level unsolvable, so a search
    /// has already discarded it.
    ///
    /// Storing 5 bytes per mutable model instead of a full state array is what
    /// lets a search hold tens of millions of states. Do not call it for a
    /// mid-settle or unsolvable state.
    pub fn restore_from_key(&mut self, key: &[u8]) {
        let level = std::sync::Arc::clone(&self.level);
        self.restore_from_key_for(key, &level.mutable_models);
    }

    /// [`Room::restore_from_key`] over an explicit model set.
    pub fn restore_from_key_for(&mut self, key: &[u8], models: &[usize]) {
        for i in 0..self.models.len() {
            self.reset_model_to_declared(i);
        }

        for (n, &index) in models.iter().enumerate() {
            self.decode_model(index, key, n);
        }

        self.last_action = Action::No;
        self.last_impact = Weight::None;
        self.last_dead_count = 0;

        self.field.fill(Room::EMPTY as i16);
        for i in 0..self.model_count() {
            self.mask(i);
        }
    }

    /// The hot path version: rewrites only `models`, leaving every other model
    /// masked where it already is.
    ///
    /// A search restores a state up to nine times per node expansion (once to
    /// read it, once per move symbol tried), so the cost of a restore sets the
    /// search's speed. [`Room::restore_from_key_for`] re-fills the whole grid
    /// and re-stamps every model - including each level's room shape, which can
    /// be a thousand cells and never moves. This touches only the handful of
    /// cells that can differ.
    ///
    /// Requires the room to already hold a state of the same level with the
    /// same frozen models in place - which is true throughout a search, since
    /// it never leaves them.
    pub fn restore_mobile(&mut self, key: &[u8], models: &[usize]) {
        // The grid depends on positions alone, so only models whose position
        // differs from the key's need lifting out and stamping back - the same
        // reasoning as the snapshot overload below. Consecutive pops are usually
        // near relatives, so most models stay put. Unmask every mover before any
        // is written back, so one restored into a cell another has not yet
        // vacated cannot be clobbered.
        if self.restore_moved.len() < models.len() {
            self.restore_moved = vec![false; models.len()];
        }

        for (n, &index) in models.iter().enumerate() {
            let offset = n * 5;
            let x = (key[offset] as u16 | (key[offset + 1] as u16) << 8) as i16;
            let y = (key[offset + 2] as u16 | (key[offset + 3] as u16) << 8) as i16;
            let differs = self.models[index].x != x || self.models[index].y != y;
            self.restore_moved[n] = differs;
            if differs {
                self.unmask(index);
            }
        }

        for (n, &index) in models.iter().enumerate() {
            self.reset_model_to_declared(index);
            self.decode_model(index, key, n);
        }

        for (n, &index) in models.iter().enumerate() {
            if self.restore_moved[n] {
                self.mask(index);
            }
        }

        self.declare_settled();
    }

    /// Copies out the mutable state of `models`, so a move can be undone with
    /// [`Room::restore_mobile_from`] instead of rebuilt from a key.
    pub fn save_mobile(&self, destination: &mut [ModelState], models: &[usize]) {
        for (n, &index) in models.iter().enumerate() {
            destination[n] = self.models[index];
        }
    }

    /// Undoes back to a snapshot taken by [`Room::save_mobile`] (C#
    /// `RestoreMobile(ReadOnlySpan<ModelState>, int[])`).
    ///
    /// This is the search's inner loop. A node expansion tries every move
    /// symbol from the same state, so all but the first need the previous move
    /// undone first - and rebuilding from the key ([`Room::restore_mobile`])
    /// re-derives every model whether it moved or not. A move touches one or
    /// two, so this copies the struct straight back and only re-stamps the grid
    /// for models whose position actually changed.
    ///
    /// Copying the struct also restores fields a key does not carry at all -
    /// TouchDir, OutDepth, the ReadyTo* flags - so unlike a key rebuild there is
    /// no question of what a settled state leaves behind.
    pub fn restore_mobile_from(&mut self, snapshot: &[ModelState], models: &[usize]) {
        assert!(snapshot.len() >= models.len(), "snapshot shorter than the model set");
        if models.len() > 64 {
            self.restore_mobile_from_many(snapshot, models);
            return;
        }

        // Unmask before any model is written back, so a model restored into a
        // cell another one has not yet vacated cannot be clobbered. Which ones
        // moved is a bit mask here (at most 64 models), not the scratch vector.
        let mut moved: u64 = 0;
        for (n, &index) in models.iter().enumerate() {
            let (current, saved) = (&self.models[index], &snapshot[n]);
            if current.x != saved.x || current.y != saved.y {
                moved |= 1 << n;
                self.unmask(index);
            }
        }

        for (n, &index) in models.iter().enumerate() {
            self.models[index] = snapshot[n];
        }

        while moved != 0 {
            let n = moved.trailing_zeros() as usize;
            moved &= moved - 1;
            self.mask(models[n]);
        }

        self.declare_settled();
    }

    /// [`Room::restore_mobile_from`] after a fast move
    /// ([`Room::last_move_was_fast`]) of the fish in slot `n` of `models`:
    /// that fish is the only thing the move changed, so only its state is
    /// copied back, and a step is undone on the grid by stepping back (the
    /// edges only). Leaves the room exactly as restore_mobile_from would
    /// (solver/docs/046).
    pub fn restore_fish_from(&mut self, snapshot: &[ModelState], models: &[usize], n: usize) {
        let index = models[n];
        let saved = snapshot[n];
        let (dx, dy) = (saved.x as i32 - self.models[index].x as i32, saved.y as i32 - self.models[index].y as i32);
        let back = match (dx, dy) {
            (0, 0) => Dir::No,
            (0, -1) => Dir::Up,
            (0, 1) => Dir::Down,
            (-1, 0) => Dir::Left,
            (1, 0) => Dir::Right,
            _ => {
                self.restore_mobile_from(snapshot, models);
                return;
            }
        };

        if back != Dir::No {
            self.step_masked(index, back);
        }

        self.models[index] = saved;
        self.declare_settled();
    }

    /// [`Room::restore_mobile_from`] for more than 64 models.
    #[cold]
    fn restore_mobile_from_many(&mut self, snapshot: &[ModelState], models: &[usize]) {
        if self.restore_moved.len() < models.len() {
            self.restore_moved = vec![false; models.len()];
        }

        for (n, &index) in models.iter().enumerate() {
            let differs = self.models[index].x != snapshot[n].x || self.models[index].y != snapshot[n].y;
            self.restore_moved[n] = differs;
            if differs {
                self.unmask(index);
            }
        }

        for (n, &index) in models.iter().enumerate() {
            self.models[index] = snapshot[n];
        }

        for (n, &index) in models.iter().enumerate() {
            if self.restore_moved[n] {
                self.mask(index);
            }
        }

        self.declare_settled();
    }

    /// After a restore: the room is fresh.
    #[inline(always)]
    fn declare_settled(&mut self) {
        self.last_action = Action::No;
        self.last_impact = Weight::None;
        self.last_dead_count = 0;
    }

    #[inline(always)]
    pub(crate) fn reset_model_to_declared(&mut self, index: usize) {
        self.models[index] = self.declared[index];
    }

    fn decode_model(&mut self, index: usize, key: &[u8], slot: usize) {
        let def = &self.level.models[index];
        let m = &mut self.models[index];
        let offset = slot * 5;

        m.x = (key[offset] as u16 | (key[offset + 1] as u16) << 8) as i16;
        m.y = (key[offset + 2] as u16 | (key[offset + 3] as u16) << 8) as i16;

        let flags = key[offset + 4];
        m.is_left = flags & 1 != 0;
        m.is_alive = flags & 2 != 0;
        m.is_out = flags & 4 != 0;
        m.is_lost = flags & 8 != 0;
        m.busy = flags & 16 != 0;

        let capacity = (flags >> 5) & 3;
        m.out_capacity = if capacity == 3 { -1 } else { capacity as i8 };

        if def.out_dir != Dir::No {
            // A spent plug stops being an output and becomes a light item.
            let live = m.out_capacity > 0;
            m.out_dir = if live { def.out_dir } else { Dir::No };
            m.weight = if live { def.weight } else { Weight::Light };
        } else {
            m.weight = if m.is_lost { Weight::None } else { def.weight };
        }
    }

    /// Position of a model, for a search's heuristics: (x, y, is_left).
    #[inline(always)]
    pub fn position(&self, model: usize) -> (i32, i32, bool) {
        let m = &self.models[model];
        (m.x as i32, m.y as i32, m.is_left)
    }
}
