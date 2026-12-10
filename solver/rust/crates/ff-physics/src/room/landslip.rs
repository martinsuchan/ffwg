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
//! something that is. Everything else falls. This is a fixpoint - rescan every
//! model until a whole pass changes nothing. It reads as O(n^2), but measured
//! it is 2 passes - not n - on the rooms that are not deep stacks, and a
//! worklist version was slower on all but one level (solver/docs/011).

use super::{Room, is_inside};

impl Room {
    /// Returns whether anything fell.
    pub(crate) fn compute_fall(&mut self) -> bool {
        self.stoned.fill(false);

        let mut changed = true;
        while changed {
            changed = false;
            for i in 0..self.model_count() {
                if self.stone_model(i) {
                    changed = true;
                }
            }
        }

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

        self.stoned.fill(false);
        let mut changed = true;
        while changed {
            changed = false;
            for i in 0..self.model_count() {
                if self.stone_model(i) {
                    changed = true;
                }
            }
        }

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

    #[inline(always)]
    fn stone_model(&mut self, model: usize) -> bool {
        if !self.is_stoned(model) && (self.is_fixed_for_fall(model) || self.is_on_pad(model)) {
            self.stoned[model] = true;
            return true;
        }

        false
    }

    fn is_on_pad(&self, model: usize) -> bool {
        // Same answer as collecting the resist frame below and testing each
        // entry, without the frame: "any fixed pad" needs no de-duplication.
        // With the whole shape inside the room, a mark whose lower neighbour is
        // also a mark sees this model itself there, so only the lower edge can
        // find a pad. Outside the room every probe has to stay, since an
        // out-of-range cell reads as the border.
        let shape = &self.level.models[model].shape;
        let (x, y) = (self.models[model].x as i32, self.models[model].y as i32);
        let inside = is_inside(shape, x, y, self.width, self.height);
        let (mark_x, mark_y) = if inside { (&shape.bottom_x, &shape.bottom_y) } else { (&shape.mark_x, &shape.mark_y) };
        for m in 0..mark_x.len() {
            let pad = self.get_model(x + mark_x[m] as i32, y + 1 + mark_y[m] as i32);
            if pad != Room::EMPTY && pad != model as i32 && self.is_fixed_for_fall(pad as usize) {
                return true;
            }
        }

        false
    }

    #[inline(always)]
    fn is_fixed_for_fall(&self, model: usize) -> bool {
        let m = &self.models[model];
        self.is_stoned(model) || self.is_wall(model) || m.is_alive || m.is_lost
    }

    #[inline(always)]
    fn is_stoned(&self, model: usize) -> bool {
        self.is_border(model) || self.stoned[model]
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
