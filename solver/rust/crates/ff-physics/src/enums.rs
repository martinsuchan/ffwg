//! Port of `Enums.cs`: the small value types every rule uses. Numeric values
//! are the C# ones (`#[repr(u8)]`, `as u8` gives the same byte): the physics
//! digest and the state codec hash/pack them by value, and `Weight` ordering
//! is used by `>=` comparisons.

/// Port of legacy/src/level/Dir.h (web/src/game/Dir.ts). Values match the
/// original's enum ordering; Lua reads these numerically via getTouchDir().
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dir {
    #[default]
    No = 0,
    Up = 1,
    Down = 2,
    Left = 3,
    Right = 4,
}

/// Port of legacy/src/level/Cube.h's Cube::eWeight (web/src/game/Cube.ts).
/// Order matters - power/weight comparisons use `>=`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Weight {
    #[default]
    None = 0,
    Light = 1,
    Heavy = 2,
    Fixed = 3,
}

/// Port of legacy/src/level/Cube.h's Cube::eAction.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    #[default]
    No = 0,
    Fall = 1,
    Move = 2,
}

/// Port of legacy/src/level/Goal.h (web/src/game/Goal.ts). The original models
/// a goal as two independent tri-states (out/alive, each TRUE/FALSE/IGNORE), but
/// only these four combinations are ever constructed - the "must NOT be out" and
/// "must NOT be alive" branches are dead code in the original too. Collapsing to
/// an enum keeps the checks branch-cheap and allocation-free.
///
/// - [`GoalKind::No`]     - out: ignore, alive: ignore
/// - [`GoalKind::Out`]    - out: TRUE,   alive: ignore
/// - [`GoalKind::Escape`] - out: TRUE,   alive: TRUE
/// - [`GoalKind::Alive`]  - out: ignore, alive: TRUE
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GoalKind {
    #[default]
    No = 0,
    Out = 1,
    Escape = 2,
    Alive = 3,
}

impl GoalKind {
    /// The C# enum member name (`"No"`, `"Out"`, `"Escape"`, `"Alive"`), as
    /// `ffsolve info` prints it (`{level.Models[i].Goal}`).
    pub fn name(self) -> &'static str {
        match self {
            GoalKind::No => "No",
            GoalKind::Out => "Out",
            GoalKind::Escape => "Escape",
            GoalKind::Alive => "Alive",
        }
    }
}

// dir2xy, indexed by Dir - no match, no allocation.
const DX: [i8; 5] = [0, 0, 0, -1, 1];
const DY: [i8; 5] = [0, -1, 1, 0, 0];

impl Dir {
    /// All five values in numeric order (`No` first).
    pub const ALL: [Dir; 5] = [Dir::No, Dir::Up, Dir::Down, Dir::Left, Dir::Right];

    /// C# `DirExtensions.X`: the column delta of one step (`Left` = -1, `Right` = 1).
    #[inline(always)]
    pub fn x(self) -> i32 {
        DX[self as usize] as i32
    }

    /// C# `DirExtensions.Y`: the row delta of one step (`Up` = -1, `Down` = 1).
    #[inline(always)]
    pub fn y(self) -> i32 {
        DY[self as usize] as i32
    }

    /// The value for a raw byte (`0..=4`), e.g. when decoding a packed state.
    /// Panics on anything else, like an out-of-range C# enum cast would surface
    /// as a broken index later.
    #[inline]
    pub fn from_u8(value: u8) -> Dir {
        Dir::ALL[value as usize]
    }
}

impl Weight {
    /// All four values in numeric order.
    pub const ALL: [Weight; 4] = [Weight::None, Weight::Light, Weight::Heavy, Weight::Fixed];

    /// The value for a raw byte (`0..=3`). Panics on anything else.
    #[inline]
    pub fn from_u8(value: u8) -> Weight {
        Weight::ALL[value as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_values_match_csharp() {
        assert_eq!([Dir::No as u8, Dir::Up as u8, Dir::Down as u8, Dir::Left as u8, Dir::Right as u8], [0, 1, 2, 3, 4]);
        assert_eq!([Weight::None as u8, Weight::Light as u8, Weight::Heavy as u8, Weight::Fixed as u8], [0, 1, 2, 3]);
        assert_eq!([Action::No as u8, Action::Fall as u8, Action::Move as u8], [0, 1, 2]);
        assert_eq!(
            [GoalKind::No as u8, GoalKind::Out as u8, GoalKind::Escape as u8, GoalKind::Alive as u8],
            [0, 1, 2, 3]
        );
        assert!(Weight::Heavy >= Weight::Light && Weight::Fixed > Weight::Heavy);
        assert_eq!(std::mem::size_of::<Dir>(), 1);
        assert_eq!(std::mem::size_of::<Weight>(), 1);
    }

    #[test]
    fn dir_deltas() {
        let deltas: Vec<(i32, i32)> = Dir::ALL.iter().map(|d| (d.x(), d.y())).collect();
        assert_eq!(deltas, [(0, 0), (0, -1), (0, 1), (-1, 0), (1, 0)]);
        for d in Dir::ALL {
            assert_eq!(Dir::from_u8(d as u8), d);
        }
    }
}
