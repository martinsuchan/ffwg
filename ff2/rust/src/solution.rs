//! Solutions as text, and their check by the literal port of the rules.
//!
//! `0LLU 1RRD`: critter 0 goes left, left, up, then critter 1 right, right, down. Critters are
//! numbered as in the game: small fish, big fish, small crabs, big crabs, seahorses, turtles,
//! snails, in file order within a species. A snail's L and R choose the sense it crawls in.
//! Turning on the spot costs nothing and is not written.

use crate::level::{Dir, Level, Species};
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

/// Plays a solution by the literal rules, the way the game plays back what it has stored: one move
/// after the other, and nothing in between but the turn a critter needs for its own move. The
/// game goes on after a move that is not possible; here that is an error, and so are moves after
/// the goal was reached.
pub fn verify(level: &Level, moves: &[Move]) -> Result<Verdict, String> {
    let mut room = Room::new(level);
    for (k, &(c, d)) in moves.iter().enumerate() {
        let at = || format!("move {} of {} ({c}{})", k + 1, moves.len(), d.letter());
        if c as usize >= level.critters.len() {
            return Err(format!("{}: no such critter", at()));
        }
        match room.step(c as usize, d) {
            Outcome::Rest => {}
            Outcome::Solved if k + 1 == moves.len() => return Ok(verdict(moves, &room)),
            Outcome::Solved => return Err(format!("{}: solved too early", at())),
            Outcome::Blocked => return Err(format!("{}: blocked", at())),
            Outcome::Lost => return Err(format!("{}: somebody dies", at())),
        }
    }
    Err("not solved at the end".into())
}

/// As `verify`, but with everything a player can do in between that the game does not count. The
/// game takes such a solution when it is played, but neither plays it back nor does the hall of
/// fame take it.
pub fn verify_uncounted(level: &Level, moves: &[Move]) -> Result<Verdict, String> {
    Ok(verdict(moves, &replay(level, moves)?.0))
}

fn verdict(moves: &[Move], room: &Room) -> Verdict {
    Verdict {
        moves: moves.len(),
        stars: room.level.stars() - room.stars_left(),
    }
}

/// Something the player can do that costs no move and is not written in a solution, nor stored by
/// the game. It matters only in two rare cases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Free {
    /// Turns a fish or a snail on the spot. A snail that falls out of the room may crawl one more
    /// step by itself, the way it looks. And after `Try`, whatever is no longer held falls at the
    /// next turn, not only after the next move.
    Turn(u8),
    /// A crab tries in vain to step up. Where objects overlap, the game draws its whole grid anew
    /// then, and finds what it had lost there.
    Try(u8, Dir),
}

impl Free {
    pub fn play(self, room: &mut Room) {
        match self {
            Free::Turn(c) => room.turn(c as usize),
            Free::Try(c, d) => _ = room.step(c as usize, d),
        }
    }
}

/// All that may be worth doing before critter `c` goes in direction `d`, with the room after it.
/// Nothing at all comes first.
pub fn free_ways<'a>(room: &Room<'a>, c: usize, d: Dir) -> Vec<(Vec<Free>, Room<'a>)> {
    let mut out = Vec::new();
    let mut add = |free: Vec<Free>| {
        let mut next = room.clone();
        free.iter().for_each(|f| f.play(&mut next));
        if next.outcome() == Outcome::Rest {
            out.push((free, next));
        }
    };
    for turn in subsets(other_snails(room, c)) {
        let snails = (0..32).filter(|s| turn >> s & 1 != 0);
        add(snails.map(Free::Turn).collect());
    }
    if !room.is_stale() {
        return out;
    }
    let level = room.level;
    let is = |c: usize, what: fn(Species) -> bool| {
        let i = level.critters[c];
        room.body[i].placed && level.objects[i].critter.is_some_and(what)
    };
    let all = 0..level.critters.len();
    let tries = (all.clone().filter(|&c| is(c, Species::is_crab)))
        .flat_map(|c| [Dir::Left, Dir::Right].map(|d| (c, d)));
    let vain = |&(c, d): &(usize, Dir)| {
        let mut next = room.clone();
        next.step(c, d) == Outcome::Blocked && !next.is_stale()
    };
    if let Some((crab, side)) = tries.into_iter().find(vain) {
        // Turned the right way before, the critter that moves need not turn after it.
        let turn = is(c, |s| !s.is_crab())
            && match d {
                Dir::Left | Dir::Right => room.body[level.critters[c]].look != d,
                _ => false,
            };
        for snails in subsets(other_snails(room, c)) {
            let snails = (0..32).filter(|s| snails >> s & 1 != 0);
            let mut free: Vec<Free> = snails.map(Free::Turn).collect();
            free.extend(turn.then_some(Free::Turn(c as u8)));
            free.push(Free::Try(crab as u8, side));
            add(free.clone());
            // Turning twice leaves everybody looking the same way.
            if let Some(t) = all.clone().find(|&c| is(c, |s| !s.is_crab())) {
                free.extend([Free::Turn(t as u8); 2]);
                add(free);
            }
        }
    }
    out
}

/// Takes out at once what waits outside the room, by turning a fish or a snail twice.
pub fn take_out(room: &mut Room) -> Option<Free> {
    if !room.is_waiting() {
        return None;
    }
    let level = room.level;
    let turns = |c: &usize| {
        let i = level.critters[*c];
        room.body[i].placed && !level.objects[i].critter.unwrap().is_crab()
    };
    let turn = Free::Turn((0..level.critters.len()).find(turns)? as u8);
    turn.play(room);
    turn.play(room);
    Some(turn)
}

/// A room on the way through a solution: what was done before each move, and since the last one.
type Way<'a> = (Room<'a>, Vec<Vec<Free>>, Vec<Free>);

/// As `verify_uncounted`. Returns the solved room and for each move what is to be done before it, and
/// sometimes one more entry for the end. That is
/// not written in a solution, so all ways are tried, and the one with the most stars counts.
pub fn replay<'a>(level: &'a Level, moves: &[Move]) -> Result<(Room<'a>, Vec<Vec<Free>>), String> {
    let mut open: Vec<Way> = vec![(Room::new(level), Vec::new(), Vec::new())];
    let mut best = None;
    let mut error = (0, "not solved at the end".to_string());
    while let Some((room, turns, since)) = open.pop() {
        let k = turns.len();
        let mut fail = |text: &str| {
            if k >= error.0 {
                error = (k + 1, text.to_string());
            }
        };
        let Some(&(c, d)) = moves.get(k) else {
            fail("not solved at the end");
            continue;
        };
        let at = format!("move {} of {} ({c}{})", k + 1, moves.len(), d.letter());
        if c as usize >= level.critters.len() {
            fail(&format!("{at}: no such critter"));
            continue;
        }
        let mut results: Vec<Way> = Vec::new();
        for (free, mut next) in free_ways(&room, c as usize, d) {
            let mut outcome = next.step(c as usize, d);
            let late = (outcome == Outcome::Rest).then(|| take_out(&mut next));
            let late = late.flatten().map_or(Vec::new(), |turn| vec![turn; 2]);
            if !late.is_empty() {
                outcome = next.outcome();
            }
            let done = outcome == Outcome::Solved && k + 1 == moves.len();
            if !done && outcome != Outcome::Rest {
                fail(&match outcome {
                    Outcome::Solved => format!("{at}: solved too early"),
                    Outcome::Blocked => format!("{at}: blocked"),
                    _ => format!("{at}: somebody dies"),
                });
                continue;
            }
            let mut turns = turns.clone();
            turns.push([since.clone(), free].concat());
            if done {
                turns.extend((!late.is_empty()).then_some(late));
                if next.stars_left() == 0 {
                    return Ok((next, turns));
                }
                let more = |b: &(Room, _)| next.stars_left() < b.0.stars_left();
                if best.as_ref().is_none_or(more) {
                    best = Some((next, turns));
                }
                continue;
            }
            if !results.iter().any(|(r, ..)| r.same_places(&next)) {
                results.push((next, turns, late));
            }
        }
        open.extend(results.into_iter().rev());
    }
    best.ok_or(error.1)
}

/// The snails in the room but critter number `c`, as a set.
fn other_snails(room: &Room, c: usize) -> u32 {
    let level = room.level;
    let snail = |s: usize| {
        let i = level.critters[s];
        level.objects[i].critter == Some(Species::Snail) && room.body[i].placed
    };
    (0..level.critters.len())
        .filter(|&s| s != c && snail(s))
        .fold(0, |set, s| set | 1 << s)
}

/// All subsets, the empty one first.
fn subsets(set: u32) -> impl Iterator<Item = u32> {
    let next = move |s: &u32| Some(s.wrapping_sub(set) & set).filter(|&s| s != 0);
    std::iter::successors(Some(0), next)
}

/// The moves in the game's own notation (one character each), as stored in a profile.
pub fn game_string(moves: &[Move]) -> String {
    moves
        .iter()
        .map(|&(c, d)| (b'!' + c * 5 + d as u8 + 1) as char)
        .collect()
}
