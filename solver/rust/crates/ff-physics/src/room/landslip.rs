//! Port of `Room.Landslip.cs`: per-round gravity. Works out which inert objects
//! are unsupported and lets them fall one cell. Port of
//! legacy/src/level/Landslip.h/.cpp (web/src/game/Landslip.ts). Fish never fall
//! - alive models count as fixed.
//!
//! The original allocates a Landslip object (and a std::set of "stoned" models)
//! every round; here the marker array is owned by the Room and just cleared, so
//! a round costs no allocation.
//!
//! "Stoned" means supported: fixed in place, or resting (transitively) on
//! something that is. Everything else falls. This is a fixpoint: the least set
//! closed under "fixed, or on a pad that is stoned". C# rescans every model
//! until a whole pass changes nothing (2 passes on most rooms, 3.7 on society,
//! solver/docs/011). The set does not depend on the scan order, so here
//! (solver/docs/046) one full pass is followed by passes over the models that
//! failed, and only while a model was stoned after one failed in the pass
//! before: a model that failed after the pass's last stoning has seen the final
//! set. A settled room so ends after one pass instead of two.

use super::{Room, is_inside};
use crate::enums::Dir;

impl Room {
    /// Returns whether anything fell.
    pub(crate) fn compute_fall(&mut self) -> bool {
        self.stone_all();

        let mut falling = false;
        for i in 0..self.model_count() {
            if self.fall_model(i) {
                falling = true;
            }
        }

        falling
    }

    /// Whether the room would stop being settled with `fish` standing at
    /// (`x`, `y`) instead of where it is: something left unsupported, or a fish
    /// left alone under a load it cannot bear. This is the exact form of "is
    /// this fish holding something up", for a search that routes fish without
    /// simulating (solver/docs/023).
    ///
    /// Runs the same support fixpoint as compute_fall and the same load test as
    /// check_dead_stress, but applies nothing: no model is told to fall or die
    /// and the room is left exactly as it was. The caller guarantees the fish's
    /// cells at the new place are free of everything but the fish itself.
    pub fn would_disturb_with_fish_at(&mut self, fish: usize, x: i32, y: i32) -> bool {
        let (old_x, old_y) = (self.models[fish].x, self.models[fish].y);

        self.unmask(fish);
        self.models[fish].x = x as i16;
        self.models[fish].y = y as i16;
        self.mask(fish);

        self.stone_all();

        let mut drops = false;
        for i in 0..self.model_count() {
            if !self.is_fixed_for_fall(i) {
                drops = true;
                break;
            }
        }

        // Nothing falls, but support may have changed hands: a heavy item that
        // two fish shared now rests on the small one alone, and kills it.
        if !drops {
            for u in 0..self.level.units.len() {
                let model = self.level.units[u].model;
                let m = &self.models[model];
                if m.is_alive && !m.is_lost && self.check_dead_stress(model) {
                    drops = true;
                    break;
                }
            }
        }

        self.unmask(fish);
        self.models[fish].x = old_x;
        self.models[fish].y = old_y;
        self.mask(fish);
        drops
    }

    /// Fills `stoned` with the support fixpoint (see the module doc).
    #[inline(always)]
    fn stone_all(&mut self) {
        // What is fixed before any support is looked at: walls, the living,
        // the lost and the border. `fall_fixed[0]` is empty water.
        self.fall_fixed[0] = false;
        for i in 0..self.models.len() {
            let m = &self.models[i];
            self.fall_fixed[i + 1] = self.is_border(i) || self.is_wall(i) || m.is_alive || m.is_lost;
        }

        let count = self.model_count();
        if count > 64 {
            self.stone_all_many();
            return;
        }

        let mut candidates: u64 = 0;
        for i in 0..count {
            if !self.fall_fixed[i + 1] {
                candidates |= 1 << i;
            }
        }

        self.stone_fixpoint(candidates);
    }

    /// The fixpoint over `candidates` (not fixed, not stoned yet), in index
    /// order, retrying the failures only while one of them may have missed a
    /// pad stoned later in the same pass (see the module doc).
    #[inline(always)]
    fn stone_fixpoint(&mut self, candidates: u64) {
        let mut pending: u64 = 0;
        let mut last_stoned = None;
        let mut rest = candidates;
        while rest != 0 {
            let i = rest.trailing_zeros() as usize;
            rest &= rest - 1;
            if self.stone_model(i) {
                last_stoned = Some(i);
            } else {
                pending |= 1 << i;
            }
        }

        // Retry the failures only while one of them may have missed a pad
        // stoned later in the same pass.
        while pending != 0 && last_stoned.is_some_and(|last| last > pending.trailing_zeros() as usize) {
            last_stoned = None;
            let mut rest = pending;
            while rest != 0 {
                let i = rest.trailing_zeros() as usize;
                rest &= rest - 1;
                if self.stone_model(i) {
                    pending &= !(1 << i);
                    last_stoned = Some(i);
                }
            }
        }
    }

    /// [`Room::stone_all`] for more than 64 models: C#'s whole-room passes.
    #[cold]
    fn stone_all_many(&mut self) {
        let mut changed = true;
        while changed {
            changed = false;
            for i in 0..self.model_count() {
                if self.stone_model(i) {
                    changed = true;
                }
            }
        }
    }

    #[inline(always)]
    fn stone_model(&mut self, model: usize) -> bool {
        if !self.fall_fixed[model + 1] && self.is_on_pad(model) {
            self.fall_fixed[model + 1] = true;
            return true;
        }

        false
    }

    /// Whether a fixed (or stoned) model lies right under this one, which is
    /// not fixed itself (so its own cells never count).
    #[inline(always)]
    fn is_on_pad(&self, model: usize) -> bool {
        // Same answer as collecting the resist frame below and testing each
        // entry, without the frame: "any fixed pad" needs no de-duplication.
        // With the shape one cell lower still inside the room, a mark whose
        // lower neighbour is also a mark sees this model itself there, so only
        // the lower edge can find a pad, and every probe is in range: the
        // precomputed offsets, one load each (`fall_fixed` is indexed by the
        // cell's content + 1). Otherwise every mark is probed, since an
        // out-of-range cell reads as the border.
        let shape = &self.level.models[model].shape;
        let (x, y) = (self.models[model].x as i32, self.models[model].y as i32);
        if is_inside(shape, x, y + 1, self.width, self.height) {
            let origin = y * self.width + x;
            for &offset in self.edge_offsets[model][Dir::Down as usize - 1].iter() {
                // SAFETY: the shape one cell down lies inside the room
                // (is_inside), and offset is the cell under one of its marks,
                // so origin + offset is a cell of the room. A cell holds
                // EMPTY (-1) or a model index, so content + 1 indexes
                // fall_fixed (slots + 1 long).
                let pad = unsafe { *self.field.get_unchecked((origin + offset) as usize) };
                if unsafe { *self.fall_fixed.get_unchecked((pad + 1) as usize) } {
                    return true;
                }
            }

            return false;
        }

        for m in 0..shape.mark_count() {
            let pad = self.get_model(x + shape.mark_x[m] as i32, y + 1 + shape.mark_y[m] as i32);
            if pad != model as i32 && self.fall_fixed[(pad + 1) as usize] {
                return true;
            }
        }

        false
    }

    /// Fixed for this round's fall: valid after [`Room::stone_all`].
    #[inline(always)]
    fn is_fixed_for_fall(&self, model: usize) -> bool {
        self.fall_fixed[model + 1]
    }

    fn fall_model(&mut self, model: usize) -> bool {
        if !self.is_fixed_for_fall(model) {
            self.action_fall(model);
            return true;
        }

        if self.clear_last_fall(model) && self.last_impact < self.models[model].weight {
            self.last_impact = self.models[model].weight;
        }

        false
    }
}
