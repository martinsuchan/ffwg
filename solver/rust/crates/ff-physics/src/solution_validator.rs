//! Port of `SolutionValidator.cs`.

use crate::room::Room;

/// The outcome of replaying a move string (C# `SolutionResult`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SolutionResult {
    pub solved: bool,
    /// Moves applied: the whole string's length when every move applied, else
    /// the index of the refused move.
    pub steps: i32,
    /// The refused symbol, `'\0'` when every move applied.
    pub failed_symbol: char,
    /// `move {i} ('{c}') is not possible`, or `None` when every move applied.
    pub error: Option<String>,
}

impl SolutionResult {
    pub fn failed(&self) -> bool {
        self.error.is_some()
    }
}

/// Replays a whole move string against a room. Port of web/src/game/
/// SolutionValidator.ts (docs/022), which is itself how the original replays a
/// saved solution.
///
/// This is the port's correctness harness: legacy/solution/*.lua holds a
/// recorded solution for 82 levels, and every one of them must drive this
/// engine to [`Room::is_solved`]. Between them they exercise pushing, chained
/// falls, crush deaths, escapes, goal_out items and multi-cell shapes, so a
/// green run is strong evidence the port matches the game. See solver/docs/001.
#[derive(Debug)]
pub struct SolutionValidator;

impl SolutionValidator {
    /// Replays `moves` against a freshly reset room. Indices count `char`s,
    /// which equal C#'s UTF-16 code units for every move symbol in use (ASCII).
    pub fn validate(room: &mut Room, moves: &str) -> SolutionResult {
        room.reset();
        let mut count = 0i32;
        for (i, symbol) in moves.chars().enumerate() {
            if !room.apply_move(symbol) {
                return SolutionResult {
                    solved: false,
                    steps: i as i32,
                    failed_symbol: symbol,
                    error: Some(format!("move {i} ('{symbol}') is not possible")),
                };
            }

            count += 1;
        }

        SolutionResult { solved: room.is_solved(), steps: count, failed_symbol: '\0', error: None }
    }
}
