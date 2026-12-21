//! Solutions as keys to press in the game, for playing them by hand: `solutions/moves/`.
//!
//! What the keys do was read from the game's own handling of them (10019b20, 1001c2a0):
//! - The number keys choose a critter by its kind, whichever one is active. No room has two of a
//!   kind but snails, and those have a key each.
//! - A fish, seahorse or turtle that looks the other way only turns at the first press.
//! - A snail crawls on for every arrow but the one straight back, which turns it. So it gets the
//!   arrow of the way it really goes, where our solutions have only the two senses of crawling.

use crate::level::{Dir, Level, Species, snail_forward};
use crate::reference::{Outcome, Room};
use crate::solution::Move;

/// One press of an arrow key. A turn does not count as a move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub dir: Dir,
    pub turn: bool,
}

/// Presses for one critter without a break.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The number key that chooses the critter.
    pub key: char,
    pub presses: Vec<Press>,
}

/// The number key for critter number `c`, and what the critter is.
pub fn critter_key(level: &Level, c: usize) -> Result<(char, &'static str), String> {
    let species = |c: usize| level.objects[level.critters[c]].critter.unwrap();
    let before = (0..c).filter(|&k| species(k) == species(c)).count();
    Ok(match (species(c), before) {
        (Species::SmallFish, 0) => ('1', "small fish"),
        (Species::BigFish, 0) => ('2', "big fish"),
        (Species::SmallCrab, 0) => ('3', "small crab"),
        (Species::BigCrab, 0) => ('4', "big crab"),
        (Species::Seahorse, 0) => ('5', "seahorse"),
        (Species::SeaTurtle, 0) => ('6', "turtle"),
        (Species::Snail, 0) => ('7', "snail"),
        (Species::Snail, 1) => ('8', "second snail"),
        (s, _) => return Err(format!("{}: no key for another {s:?}", level.name)),
    })
}

/// The keys for a solution. It is replayed by the literal rules, which know where the critters
/// look and what the snails hold on to.
pub fn rows(level: &Level, moves: &[Move]) -> Result<Vec<Row>, String> {
    let mut room = Room::new(level);
    let mut out: Vec<Row> = Vec::new();
    for (k, &(c, d)) in moves.iter().enumerate() {
        let c = c as usize;
        let at = || format!("{}: move {} of {}", level.name, k + 1, moves.len());
        let object = *level.critters.get(c).ok_or_else(at)?;
        let (key, _) = critter_key(level, c)?;
        let body = &room.body[object];
        let (dir, turn) = match level.objects[object].critter.unwrap() {
            Species::Snail => (snail_forward(d, body.stick), body.look != d),
            s if s.is_fish() => (d, d == body.look.opposite()),
            _ => (d, false),
        };
        if out.last().is_none_or(|r| r.key != key) {
            let presses = Vec::new();
            out.push(Row { key, presses });
        }
        let presses = &mut out.last_mut().unwrap().presses;
        if turn {
            presses.push(Press { dir, turn });
        }
        presses.push(Press { dir, turn: false });
        match room.step(c, d) {
            Outcome::Rest => {}
            Outcome::Solved if k + 1 == moves.len() => return Ok(out),
            o => return Err(format!("{}: {o:?}", at())),
        }
    }
    Err(format!("{}: not solved at the end", level.name))
}

fn arrow(p: Press) -> char {
    match (p.turn, p.dir) {
        (false, Dir::Left) => '🠈',
        (false, Dir::Right) => '🠊',
        (false, Dir::Up) => '🠉',
        (false, Dir::Down) => '🠋',
        (true, Dir::Left) => '←',
        (true, Dir::Right) => '→',
        (true, Dir::Up) => '↑',
        (true, Dir::Down) => '↓',
    }
}

/// A solution as a file to play from: one line for each time the critter changes,
/// which begins with its name. A wider gap
/// comes with every change of direction and after five equal arrows, to keep one's place.
pub fn text(level: &Level, moves: &[Move]) -> Result<String, String> {
    let rows = rows(level, moves)?;
    let mut out = match (level.number, &level.title) {
        (Some(n), Some(t)) => format!("Level: {n} {t} ({})\n", moves.len()),
        _ => format!("Level: {} ({})\n", level.name, moves.len()),
    };
    let critters: Vec<(char, &str)> = (0..level.critters.len())
        .map(|c| critter_key(level, c))
        .collect::<Result<_, _>>()?;
    let keys: Vec<String> = critters.iter().map(|(k, n)| format!("{k} = {n}")).collect();
    out += &format!("Keys: {}\n\n", keys.join(", "));
    let width = critters
        .iter()
        .map(|(_, name)| name.len())
        .max()
        .unwrap_or(0);
    for row in rows {
        let name = critters.iter().find(|(key, _)| *key == row.key).unwrap().1;
        out += &format!("{name:width$} ");
        let (mut last, mut equal) = (None, 0);
        for p in row.presses {
            equal = if last == Some(p.dir) { equal + 1 } else { 0 };
            if last.is_some() && equal % 5 == 0 {
                out.push(' ');
            }
            last = Some(p.dir);
            out.push(' ');
            out.push(arrow(p));
        }
        out.push('\n');
    }
    Ok(out)
}
