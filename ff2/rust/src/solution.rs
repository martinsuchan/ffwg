//! Solutions as text, and their check by the literal port of the rules.
//!
//! `0LLU 1RRD`: critter 0 goes left, left, up, then critter 1 right, right, down. Critters are
//! numbered as in the game: small fish, big fish, small crabs, big crabs, seahorses, turtles,
//! snails, in file order within a species. A snail's L and R choose the sense it crawls in.
//! Turning on the spot costs nothing and is not written.

use crate::level::{Dir, Level};
use crate::reference::{Outcome, Room};

pub type Move = (u8, Dir);

pub fn format(moves: &[Move]) -> String {
    let mut out = String::new();
    let mut last = None;
    for &(c, d) in moves {
        if last != Some(c) {
            if last.is_some() {
                out.push(' ');
            }
            out.push((b'0' + c) as char);
            last = Some(c);
        }
        out.push(d.letter());
    }
    out
}

pub fn parse(text: &str) -> Result<Vec<Move>, String> {
    let mut critter = None;
    let mut out = Vec::new();
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        if let Some(d) = c.to_digit(10) {
            critter = Some(d as u8);
        } else {
            let dir = Dir::from_letter(c).ok_or(format!("unexpected character {c:?}"))?;
            out.push((critter.ok_or("a move without a critter")?, dir));
        }
    }
    Ok(out)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Verdict {
    pub moves: usize,
    pub stars: usize,
}

/// Replays a solution by the literal rules. Moves after the goal was reached are an error.
pub fn verify(level: &Level, moves: &[Move]) -> Result<Verdict, String> {
    let mut room = Room::new(level);
    for (k, &(c, d)) in moves.iter().enumerate() {
        let at = || format!("move {} of {} ({c}{})", k + 1, moves.len(), d.letter());
        if c as usize >= level.critters.len() {
            return Err(format!("{}: no such critter", at()));
        }
        match room.step(c as usize, d) {
            Outcome::Rest => {}
            Outcome::Solved if k + 1 == moves.len() => {
                return Ok(Verdict {
                    moves: k + 1,
                    stars: level.stars() - room.stars_left(),
                });
            }
            Outcome::Solved => return Err(format!("{}: solved too early", at())),
            Outcome::Blocked => return Err(format!("{}: blocked", at())),
            Outcome::Lost => return Err(format!("{}: somebody dies", at())),
        }
    }
    Err("not solved at the end".into())
}

/// The moves in the game's own notation (one character each), as stored in a profile.
pub fn game_string(moves: &[Move]) -> String {
    moves
        .iter()
        .map(|&(c, d)| (b'!' + c * 5 + d as u8 + 1) as char)
        .collect()
}
