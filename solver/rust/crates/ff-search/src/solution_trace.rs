//! Port of `SolutionTrace.cs`: one twin-canonical state key per prefix of a solution.

use std::sync::Arc;

use ff_physics::{Level, Room, SolutionValidator};

use crate::item_symmetry::ItemSymmetry;

/// A twin-canonical state key (C# keeps it as a Latin-1 `string`; ordinal string
/// comparison is byte comparison, so bytes compare and hash the same).
pub type TraceKey = Box<[u8]>;

const F: usize = 5;

/// What [`crate::solution_diff::SolutionDiff`] and
/// [`crate::solution_smoother::SolutionSmoother`] fail with on bad input.
#[derive(Debug)]
pub enum SolutionError {
    /// C# `ArgumentException(message, param)`: a move string that does not solve
    /// the level. `param` is C#'s `ParamName` (`moves`, `current`, `reference`),
    /// which the CLI reads to name the file at fault.
    Argument { message: &'static str, param: &'static str },
    /// The room could not be built (C# `new Room(level)` throws).
    Physics(ff_physics::Error),
}

impl SolutionError {
    /// C#'s `ex.ParamName` (`None` for a physics error).
    pub fn param_name(&self) -> Option<&'static str> {
        match self {
            SolutionError::Argument { param, .. } => Some(param),
            SolutionError::Physics(_) => None,
        }
    }
}

impl std::fmt::Display for SolutionError {
    /// C#'s `ex.Message`: .NET appends ` (Parameter 'name')` to an `ArgumentException`'s message.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SolutionError::Argument { message, param } => write!(f, "{message} (Parameter '{param}')"),
            SolutionError::Physics(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for SolutionError {}

impl From<ff_physics::Error> for SolutionError {
    fn from(e: ff_physics::Error) -> Self {
        SolutionError::Physics(e)
    }
}

/// One state key per prefix of a solution, for lining two solutions up by the
/// states they pass through ([`crate::solution_smoother::SolutionSmoother`],
/// [`crate::solution_diff::SolutionDiff`]).
///
/// The keys are [`Room::write_state_key`] with identical items merged
/// ([`ItemSymmetry`], docs/022): the 5-byte fields of a class of identical items
/// are sorted within its slots, so a state in which two of them traded places
/// counts as the same state. The physics cannot tell such states apart (checked by
/// SymmetrySound), so one stands in for the other - as in the A* search. Unlike the
/// web compare view's fingerprint the key keeps facing (and Busy / plug capacity).
pub struct SolutionTrace {
    room: Room,
    key_buf: Vec<u8>,
    classes: Vec<Vec<usize>>,
}

impl SolutionTrace {
    /// Builds the room (C# `new Room(level)` throws where this returns `Err`).
    pub fn new(level: &Arc<Level>) -> ff_physics::Result<SolutionTrace> {
        let room = Room::new(Arc::clone(level))?;
        let key_buf = vec![0u8; room.state_key_size()];
        let classes = ItemSymmetry::classes(level, &level.mutable_models);
        Ok(SolutionTrace { room, key_buf, classes })
    }

    /// The room the keys are read from; callers may move it and read [`Self::key`] again.
    pub fn room(&self) -> &Room {
        &self.room
    }

    pub fn room_mut(&mut self) -> &mut Room {
        &mut self.room
    }

    /// True when `moves` solves the level (replays from the start; leaves the room moved).
    pub fn solves(&mut self, moves: &str) -> bool {
        SolutionValidator::validate(&mut self.room, moves).solved
    }

    /// The twin-canonical key of the room's current (settled) state.
    pub fn key(&mut self) -> TraceKey {
        self.room.write_state_key(&mut self.key_buf);
        for members in &self.classes {
            canonicalize(&mut self.key_buf, members);
        }

        self.key_buf.as_slice().into()
    }

    /// Replays `moves` from the start: keys[i] = the state before move i (so after
    /// move i-1), keys[n] = the final state. `Err` (C# throws
    /// `InvalidOperationException`) with `move {i} ('{c}') is not possible`.
    pub fn trace(&mut self, moves: &str) -> Result<Vec<TraceKey>, String> {
        let mut keys = Vec::with_capacity(moves.len() + 1);
        self.room.reset();
        keys.push(self.key());
        for (i, symbol) in moves.chars().enumerate() {
            if !self.room.apply_move(symbol) {
                return Err(format!("move {i} ('{symbol}') is not possible"));
            }

            keys.push(self.key());
        }

        Ok(keys)
    }
}

/// Sorts the 5-byte key fields of one class of identical items into its slots.
fn canonicalize(key: &mut [u8], members: &[usize]) {
    // Insertion sort: classes are small, and usually already in order.
    for i in 1..members.len() {
        let mut v = [0u8; F];
        v.copy_from_slice(&key[members[i] * F..members[i] * F + F]);
        let mut j = i as isize - 1;
        while j >= 0 && key[members[j as usize] * F..members[j as usize] * F + F] > v[..] {
            let (from, to) = (members[j as usize] * F, members[j as usize + 1] * F);
            key.copy_within(from..from + F, to);
            j -= 1;
        }

        let to = members[(j + 1) as usize] * F;
        key[to..to + F].copy_from_slice(&v);
    }
}
