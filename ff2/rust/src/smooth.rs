//! Puts the moves of a solution in an order that reads like a person's: as few changes from one
//! critter to another as possible, then as few changes of direction. The length stays.
//!
//! In a window of the solution, all orders of its moves are tried that end in the same state (or
//! solve the room with the same stars), by layers, and the best one is taken. Each critter keeps the order of its own moves in long windows;
//! in short ones, and within the moves of one critter, that is free as well. The rules are those of
//! the game's playback (`Rules::strict`), so the result plays back if the solution did.

use crate::physics::{Outcome, Room, Rules, State};
use crate::solution::Move;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::hash_map::Entry;

/// Changes of critter, and changes of direction while one critter goes on.
pub fn measure(moves: &[Move]) -> (usize, usize) {
    let critters = moves.windows(2).filter(|w| w[0].0 != w[1].0).count();
    let changes = moves.windows(2).filter(|w| w[0] != w[1]).count();
    (critters, changes - critters)
}

/// A change of critter counts more than all changes of direction a window can have.
const CRITTER: u32 = 1 << 12;

fn change(from: Option<Move>, to: Move) -> u32 {
    match from {
        Some((c, _)) if c != to.0 => CRITTER,
        Some(m) if m != to => 1,
        _ => 0,
    }
}

/// A window length, whether critters may also change the order of their own moves, and how many
/// states to look at before giving up.
const PLAN: [(usize, bool, usize); 7] = [
    (8, true, 5_000),
    (12, false, 5_000),
    (16, true, 10_000),
    (24, false, 10_000),
    (32, true, 10_000),
    (48, false, 20_000),
    (96, false, 20_000),
];

struct Node {
    state: State,
    /// How many moves of each lane were made, 8 bits each.
    made: u128,
    last: Option<Move>,
    cost: u32,
    from: usize,
}

struct Smoother<'a> {
    room: Room<'a>,
    moves: Vec<Move>,
    /// The state before each move, and the last one.
    states: Vec<State>,
}

impl Smoother<'_> {
    /// Plays the moves `from..to`, and writes down the states.
    fn play(&mut self, from: usize, to: usize) -> Result<(), String> {
        let n = self.moves.len();
        self.room.load(&self.states[from]);
        for i in from..to {
            let (c, d) = self.moves[i];
            let outcome = self.room.step(c as usize, d);
            let fine = match i + 1 == n {
                true => outcome == Outcome::Solved,
                false => outcome == Outcome::Rest,
            };
            if !fine {
                return Err(format!("move {} of {n}: {outcome:?}", i + 1));
            }
            let state = self.room.state.clone();
            match self.states.get_mut(i + 1) {
                Some(s) => *s = state,
                None => self.states.push(state),
            }
            if i + 1 < n {
                self.room.commit();
            }
        }
        self.room.undo();
        Ok(())
    }

    /// The best order of the moves `lo..hi`, if it is better than theirs.
    fn reorder(&mut self, lo: usize, hi: usize, free: bool, most: usize) -> Option<Vec<Move>> {
        let window = &self.moves[lo..hi];
        let before = (lo > 0).then(|| self.moves[lo - 1]);
        let after = self.moves.get(hi).copied();
        let old = (window.iter().copied().chain(after))
            .fold((0, before), |(cost, last), m| {
                (cost + change(last, m), Some(m))
            })
            .0;

        // Moves in one lane keep their order.
        let mut lanes: Vec<Vec<Move>> = Vec::new();
        for &m in window {
            let same = |l: &&mut Vec<Move>| l[0].0 == m.0 && (!free || l[0].1 == m.1);
            match lanes.iter_mut().find(same) {
                Some(l) => l.push(m),
                None => lanes.push(vec![m]),
            }
        }
        if lanes.len() < 2 || lanes.len() > 16 {
            return None;
        }
        let made = |set: u128, lane: usize| (set >> (8 * lane)) as usize & 0xff;
        // Never more than what the rest costs: each critter that still has to move needs a change,
        // and so does the move after the window, unless its critter can be the last one.
        let least = |set: u128, last: Option<Move>| {
            let mut left = 0u32;
            for (k, l) in lanes.iter().enumerate() {
                left |= ((made(set, k) < l.len()) as u32) << l[0].0;
            }
            let others = left & !last.map_or(0, |m| 1 << m.0);
            let back = after.is_some_and(|m| match left {
                0 => last.is_some_and(|l| l.0 != m.0),
                _ => left >> m.0 & 1 == 0,
            });
            // The first critter of the whole solution comes for nothing.
            let first = (last.is_none() && left != 0) as u32;
            (others.count_ones() - first + back as u32) * CRITTER
        };
        if least(0, before) >= old {
            return None;
        }

        let goal = &self.states[hi];
        let mut nodes = vec![Node {
            state: self.states[lo].clone(),
            made: 0,
            last: before,
            cost: 0,
            from: 0,
        }];
        let mut layer = 0..1;
        for i in lo..hi {
            let mut known: HashMap<(u128, Option<Move>, State), usize> = HashMap::new();
            for at in layer.clone() {
                self.room.load(&nodes[at].state);
                for (k, l) in lanes.iter().enumerate() {
                    let n = &nodes[at];
                    let Some(&m) = l.get(made(n.made, k)) else {
                        continue;
                    };
                    let cost = n.cost + change(n.last, m);
                    let made = n.made + (1 << (8 * k));
                    if cost + least(made, Some(m)) >= old {
                        continue;
                    }
                    let outcome = self.room.step(m.0 as usize, m.1);
                    let wanted = match i + 1 == self.moves.len() {
                        true => Outcome::Solved,
                        false => Outcome::Rest,
                    };
                    let fits = match () {
                        // Where everything lies does not matter once the room is solved.
                        _ if i + 1 == self.moves.len() => self.room.state.stars == goal.stars,
                        _ if i + 1 == hi => self.room.state == *goal,
                        _ => true,
                    };
                    if outcome == wanted && fits {
                        let state = self.room.state.clone();
                        let node = |state| Node {
                            state,
                            made,
                            last: Some(m),
                            cost,
                            from: at,
                        };
                        match known.entry((made, Some(m), state)) {
                            Entry::Occupied(e) => {
                                let n = &mut nodes[*e.get()];
                                if cost < n.cost {
                                    (n.cost, n.from) = (cost, at);
                                }
                            }
                            Entry::Vacant(e) => {
                                let state = e.key().2.clone();
                                e.insert(nodes.len());
                                nodes.push(node(state));
                            }
                        }
                    }
                    self.room.undo();
                }
                if nodes.len() > most {
                    return None;
                }
            }
            layer = layer.end..nodes.len();
        }
        let whole = |k: &usize| {
            let n = &nodes[*k];
            n.cost + after.map_or(0, |m| change(n.last, m))
        };
        let mut at = layer.min_by_key(whole).filter(|k| whole(k) < old)?;
        let mut out = Vec::new();
        while at > 0 {
            out.push(nodes[at].last.unwrap());
            at = nodes[at].from;
        }
        out.reverse();
        Some(out)
    }
}

/// The same moves in a better order; the same order if there is none. Needs `Rules::strict`.
pub fn smooth(rules: &Rules, moves: &[Move]) -> Result<Vec<Move>, String> {
    let room = Room::new(rules);
    let mut s = Smoother {
        states: vec![room.state.clone()],
        room,
        moves: moves.to_vec(),
    };
    let n = moves.len();
    s.play(0, n)?;
    // Windows with no better order. The states follow from the moves before.
    let mut done: HashSet<(usize, bool, Vec<Move>, State)> = HashSet::new();
    loop {
        let mut better = false;
        for (len, free, most) in PLAN {
            for lo in (0..n).step_by(len / 4) {
                let hi = (lo + len).min(n);
                let around = s.moves[lo.saturating_sub(1)..(hi + 1).min(n)].to_vec();
                let key = (lo, free, around, s.states[lo].clone());
                if hi - lo < 2 || done.contains(&key) {
                    continue;
                }
                match s.reorder(lo, hi, free, most) {
                    Some(new) => {
                        s.moves[lo..hi].copy_from_slice(&new);
                        s.play(lo, hi)?;
                        better = true;
                    }
                    None => _ = done.insert(key),
                }
            }
        }
        if !better {
            return Ok(s.moves);
        }
    }
}
