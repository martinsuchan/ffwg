//! Port of `ModelState.cs`: [`ModelState`] (mutable, per room), [`ModelDef`]
//! and [`UnitDef`] (immutable, per level).

use crate::enums::{Dir, GoalKind, Weight};
use crate::shape::Shape;

/// Everything that changes about one model during play. Port of the mutable
/// half of legacy/src/level/Cube.h plus Rules.h's per-model bookkeeping
/// (web/src/game/Cube.ts + Rules.ts), flattened into a struct so a whole room's
/// state is two contiguous arrays that can be snapshotted with a memcpy.
///
/// Immutable per-model data (shape, power, control symbols) lives in
/// [`ModelDef`] instead, so it is shared and never copied.
///
/// Deliberately absent vs. the browser port: moveStreak (a visual swim-speed
/// counter, docs/017), and the animation/dialog fields - the solver has no
/// rendering. See solver/docs/001.
///
/// Field order and widths are the C# struct's, one for one (`#[repr(C)]`, same
/// sequential order). The physics digest hashes every field, so none may be
/// dropped, merged or widened. `Default` is the C# `default(ModelState)`: all
/// zero (`Dir::No`, `Weight::None`, `false`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ModelState {
    pub x: i16,
    pub y: i16,

    /// Mutable: changeGoingOut() raises it to Fixed, changeRemove() drops it to None.
    pub weight: Weight,

    pub is_alive: bool,
    pub is_out: bool,
    pub is_lost: bool,
    pub is_left: bool,

    /// legacy Cube::m_busy - a fish frozen out of player control (windoze only).
    pub busy: bool,

    /// "output_DIR" plug direction (windoze's spuntik); [`Dir::No`] for every normal model.
    pub out_dir: Dir,

    /// How many more fish this plug absorbs before becoming a normal light item.
    pub out_capacity: i8,

    // --- Rules state (legacy Rules.h's per-model fields) ---
    /// Move decided this round, applied at the start of the next one (see docs/007).
    pub dir: Dir,

    /// Direction this model pushed against something it couldn't move (legacy Rules::m_touchDir).
    pub touch_dir: Dir,

    pub ready_to_die: bool,
    pub ready_to_turn: bool,
    pub ready_to_active: bool,
    pub pushing: bool,
    pub last_fall: bool,

    pub out_depth: i16,

    /// Rounds left before a corpse unmasks and is removed - see Room's DeathRemoveRounds.
    pub death_rounds_left: u8,
}

impl ModelState {
    /// The state key's flags byte ([`crate::Room::write_state_key_for`]):
    /// is_left | is_alive<<1 | is_out<<2 | is_lost<<3 | busy<<4 |
    /// (out_capacity & 3)<<5.
    #[inline(always)]
    pub fn key_flags(&self) -> u8 {
        (self.is_left as u8)
            | ((self.is_alive as u8) << 1)
            | ((self.is_out as u8) << 2)
            | ((self.is_lost as u8) << 3)
            | ((self.busy as u8) << 4)
            // windoze's output plug turns into a normal item as it is used up.
            | (((self.out_capacity as u8) & 3) << 5)
    }
}

/// The immutable half of a model: what the level file declared. Shared by every
/// Room built from the same [`crate::Level`], so search threads and snapshots
/// never copy it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelDef {
    /// The level file's kind string ("fish_small", "item_light", "output_left",
    /// "fish_extra-wxyz", ... and "border" for the border model).
    pub kind: String,

    pub shape: Shape,

    pub weight: Weight,

    /// Immutable - only [`ModelState::weight`] ever changes.
    pub power: Weight,

    pub is_alive: bool,

    pub goal: GoalKind,

    pub is_left: bool,

    pub x: i16,

    pub y: i16,

    /// [`Dir::No`] except on output_* plugs.
    pub out_dir: Dir,

    /// 0 except on output_* plugs (2).
    pub out_capacity: i8,
}

/// A driveable fish. Port of legacy/src/level/Unit.h (web/src/game/Unit.ts),
/// reduced to what a solver needs: the recorded move symbols. The interactive
/// keyboard/mouse layer (KeyControl, driveBorrowed, the active-fish scheme) is
/// deliberately dropped - a move symbol names both the fish and the direction on
/// its own, which is exactly what makes the search's successor generation
/// independent of which fish is "active". See solver/docs/001.
///
/// Symbols are `char` (C# `char`): ASCII in every real level, but an extra
/// fish's symbols come verbatim from its kind string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UnitDef {
    /// Index into [`crate::Level::models`] (C# `int Model`).
    pub model: usize,

    pub up: char,

    pub down: char,

    pub left: char,

    pub right: char,
}

impl UnitDef {
    /// The four symbols in the C# successor order: up, down, left, right
    /// (`Room.GetMoveSymbols` emits them in this order per unit).
    #[inline]
    pub fn symbols(&self) -> [char; 4] {
        [self.up, self.down, self.left, self.right]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_the_csharp_struct() {
        // Sequential layout like C#: 2+2 + 1 + 5 bools + 1 + 1 + 1+1 + 5 bools + pad + 2 + 1 + pad.
        assert_eq!(std::mem::size_of::<ModelState>(), 24);
        let zero = ModelState::default();
        assert_eq!((zero.weight, zero.dir, zero.out_dir, zero.out_capacity), (Weight::None, Dir::No, Dir::No, 0));
    }
}
