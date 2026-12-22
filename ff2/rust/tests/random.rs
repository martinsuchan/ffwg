//! Random small rooms, every reachable state and every move of each: the fast physics against the
//! literal rules, packed keys, the lower bounds against the true distances, and both exact
//! searches against the shortest solution. The game's own rooms are not needed here, and these
//! rooms reach combinations that the game's rooms do not have.
//! FF2_RANDOM_ROOMS sets the number of rooms (default 6,000), FF2_RANDOM_SEED the first of them.

mod common;

use common::{
    Random, compare, describe, draw, looks_right, overlapping_room, random_room, state_of,
};
use ff2solve::codec::Codec;
use ff2solve::estimate::{Estimate, NEVER};
use ff2solve::layers::{LayerOptions, LayerSearch};
use ff2solve::level::{Dir, Goal, Level, Species};
use ff2solve::physics::{Room, Rules, State};
use ff2solve::reference::{self, Outcome};
use ff2solve::search::{Aim, End, Finish, Options, Search};
use ff2solve::solution;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Most states of a room; larger rooms are only checked up to here.
const MOST: usize = 1500;

type Key = (Vec<(i32, u8)>, u64, u64, Vec<(u16, u8)>, u64);

fn key(s: &State) -> Key {
    let here = |m: usize| s.placed >> m & 1 != 0;
    let one = |m: usize| match here(m) {
        true => (s.pos[m], s.stick[m] as u8),
        false => (i32::MIN, 0),
    };
    (
        (0..s.pos.len()).map(one).collect(),
        s.placed,
        s.stars,
        s.odd.clone(),
        s.looks,
    )
}

/// All states a room can come to, with what every move leads to.
struct Graph {
    states: Vec<State>,
    /// (from, to); `to` is `None` for a solved room, with the stars left there.
    moves: Vec<(usize, Option<usize>, u64)>,
    /// Moves that the bounds are not made for: they solve the room by a way through a wall, or a
    /// critter goes to leave the room and drags along what is inside it.
    breaches: Vec<(usize, Option<usize>, u64)>,
    complete: bool,
    /// Some move can end in two ways, as a snail was turned before it or not.
    two_ways: bool,
}

/// Plays every move in every state by both sets of rules. With `Rules::strict` nothing is done
/// between two moves, and states that differ only in where a fish looks are looked at one by one.
fn explore(level: &Level, rules: &Rules) -> Graph {
    let start = reference::Room::new(level);
    let mut fast = Room::new(rules);
    let mut slow = vec![start.clone()];
    let mut states = vec![state_of(rules, &start)];
    let all_looks = |room: &reference::Room| match rules.strict {
        true => looks_right(level, room),
        false => 0,
    };
    let mut known = HashMap::from([((key(&states[0]), all_looks(&start)), 0)]);
    let mut moves = Vec::new();
    let mut breaches = Vec::new();
    let mut two_ways = false;
    let mut next = 0;
    while next < states.len() && states.len() < MOST {
        for (c, d) in (0..level.critters.len()).flat_map(|c| Dir::ALL.map(|d| (c, d))) {
            // What a search gets for this move.
            fast.load(&states[next]);
            fast.looks = 0;
            let mut ways = Vec::new();
            fast.results(c, d, |fast, outcome| ways.push((outcome, key(&fast.state))));
            assert!(
                fast.state == states[next],
                "undo of {c}{}: {}",
                d.letter(),
                describe(level)
            );
            two_ways |= ways.iter().any(|w| *w != ways[0]);
            // What the literal rules give, with anything free done before the move.
            let before = match rules.strict {
                true => vec![(Vec::new(), slow[next].clone())],
                false => solution::free_ways(&slow[next], c, d),
            };
            assert!(!rules.strict || ways.len() == 1);
            for (free, before) in before {
                let mut room = before.clone();
                if !rules.strict {
                    room.forget_falls();
                }
                fast.load(&state_of(rules, &room));
                fast.looks = looks_right(level, &room);
                let (mut a, b) = (room.step(c, d), fast.step(c, d));
                if !rules.strict && a == Outcome::Rest && solution::take_out(&mut room).is_some() {
                    a = room.outcome();
                }
                let what = || {
                    let from = draw(level, &before);
                    let to = draw(level, &room);
                    format!(
                        "{free:?} {c}{} from\n{from}to (literal rules)\n{to}in {}",
                        d.letter(),
                        describe(level)
                    )
                };
                // After a try in vain the room need not be at rest, so it cannot be loaded.
                let tried = free.iter().any(|f| matches!(f, solution::Free::Try(..)));
                if !tried {
                    assert_eq!(a, b, "{}", what());
                    let e = (a == Outcome::Rest).then(|| compare(&room, &fast));
                    if let Some(e) = e.flatten() {
                        panic!("{e}, {}", what());
                    }
                }
                let after = state_of(rules, &room);
                if a != Outcome::Blocked && a != Outcome::Lost {
                    let way = (a, key(&after));
                    assert!(
                        ways.contains(&way),
                        "no search finds {way:?} in {ways:?} {}",
                        what()
                    );
                }
                // Critters leave by themselves, also part of the way.
                let from = &states[next];
                let leaves = (0..rules.critters).any(|m| {
                    let far = (rules.x(after.pos[m]) - rules.x(from.pos[m])).abs()
                        + (rules.y(after.pos[m]) - rules.y(from.pos[m])).abs();
                    let gone = after.placed >> m & 1 == 0 || rules.is_fish(m) && far > 1;
                    from.placed >> m & 1 != 0 && gone
                });
                let dragged = leaves && !from.odd.is_empty();
                if a == Outcome::Rest {
                    let to = *known
                        .entry((key(&after), all_looks(&room)))
                        .or_insert_with(|| {
                            states.push(after);
                            slow.push(room.clone());
                            states.len() - 1
                        });
                    match dragged {
                        true => breaches.push((next, Some(to), 0)),
                        false => moves.push((next, Some(to), 0)),
                    }
                } else if a == Outcome::Solved {
                    let hole = |&(c, _): &(u16, u8)| rules.walls[c as usize] != 0;
                    match dragged || after.odd.iter().any(hole) {
                        true => breaches.push((next, None, after.stars)),
                        false => moves.push((next, None, after.stars)),
                    }
                }
            }
        }
        next += 1;
    }
    let complete = next == states.len();
    Graph {
        states,
        moves,
        breaches,
        complete,
        two_ways,
    }
}

/// Moves left from every state to a solution, by going backward.
fn distances(g: &Graph, all_stars: bool) -> Vec<u32> {
    let mut back = vec![Vec::new(); g.states.len()];
    let mut left = vec![NEVER; g.states.len()];
    let mut queue = Vec::new();
    for &(from, to, stars) in &g.moves {
        match to {
            Some(to) => back[to].push(from),
            None if (stars == 0 || !all_stars) && left[from] == NEVER => {
                left[from] = 1;
                queue.push(from);
            }
            None => {}
        }
    }
    let mut next = 0;
    while next < queue.len() {
        let to = queue[next];
        next += 1;
        for &from in &back[to] {
            if left[from] == NEVER {
                left[from] = left[to] + 1;
                queue.push(from);
            }
        }
    }
    left
}

/// Equal keys mean equal states, except that equal movers may have swapped their places.
fn check_codec(codec: &Codec, rules: &Rules, g: &Graph, held: &[bool], what: &str) {
    let sorted = |s: &State| {
        let (mut places, placed, stars, odd, looks) = key(s);
        for m in 0..rules.movers.len() {
            let class: Vec<usize> = codec.equal_to(m).collect();
            if class.iter().all(|&o| o >= m) {
                let look = |o: usize| (looks >> o & 1) as u8;
                let one = |&o: &usize| (places[o].0, places[o].1 | look(o) << 2);
                let mut all: Vec<_> = class.iter().map(one).collect();
                all.sort_unstable();
                for (&o, p) in class.iter().zip(all) {
                    places[o] = p;
                }
            }
        }
        let odd: Vec<u16> = odd.iter().map(|&(c, _)| c).collect();
        (places, placed.count_ones(), stars, odd)
    };
    let mut seen = HashMap::new();
    let (mut bytes, mut again) = (Vec::new(), Vec::new());
    let mut unpacked = rules.start.clone();
    for (s, _) in g.states.iter().zip(held).filter(|(_, h)| **h) {
        codec.layout(s, &mut bytes);
        let critters = codec.critters(s);
        let plain = sorted(s);
        let old = seen.insert((bytes.clone(), critters), plain.clone());
        assert!(
            old.is_none_or(|o| o == plain),
            "two states, one key: {what}"
        );
        codec.place_layout(&bytes, &mut unpacked);
        codec.place_critters(critters, &mut unpacked);
        codec.place_odd(&bytes, &mut unpacked);
        codec.layout(&unpacked, &mut again);
        assert!(again == bytes && codec.critters(&unpacked) == critters);
        assert_eq!(sorted(&unpacked), plain, "unpacked: {what}");
        if !s.odd.is_empty() {
            assert!(key(&unpacked) == key(s), "unpacked: {what}");
        }
        if let Some(space) = codec.critter_space() {
            let number = codec.critter_number(s);
            assert!(number < space, "number: {what}");
            codec.place_critter_number(number, &mut unpacked);
            assert_eq!(codec.critters(&unpacked), critters, "number: {what}");
        }
    }
    // Of odd cells the plain form does not say who is in them.
    let mut plain: Vec<_> = seen.values().filter(|p| p.3.is_empty()).collect();
    let keys = plain.len();
    plain.sort_unstable();
    plain.dedup();
    assert_eq!(keys, plain.len(), "one state, two keys: {what}");
}

#[test]
fn every_move_of_random_rooms() {
    every_move(random_room, true, false);
}

/// The same with nothing but the moves, as the game plays back a solution.
#[test]
fn every_move_played_back() {
    every_move(random_room, true, true);
}

#[test]
fn every_move_played_back_where_movers_overlap() {
    every_move(overlapping_room, false, true);
}

/// Where movers share cells the game's grid remembers the past, and a mover can be dragged into a
/// wall.
#[test]
fn every_move_where_movers_overlap() {
    every_move(overlapping_room, false, false);
}

/// An aim without a lower bound.
struct Blind(bool);

impl Aim for Blind {
    fn tag(&self, _: &State) -> u32 {
        0
    }

    fn estimate(&self, _: &State, _: u32) -> u32 {
        0
    }

    fn accepts_end(&self, s: &State) -> bool {
        !self.0 || s.stars == 0
    }
}

/// Says how to repeat a room that failed.
struct Repeat(u64);

impl Drop for Repeat {
    fn drop(&mut self) {
        if std::thread::panicking() {
            println!("repeat with FF2_RANDOM_SEED={} FF2_RANDOM_ROOMS=1", self.0);
        }
    }
}

/// `apart`: nothing shares cells to begin with. The lower bounds hold where things do, too, but for
/// the one for objects to be moved. `strict`: only what the game can play back.
fn every_move(draw_room: fn(&mut Random) -> Level, apart: bool, strict: bool) {
    let rooms = std::env::var("FF2_RANDOM_ROOMS").map_or(6000, |s| s.parse().unwrap());
    let seeds = std::env::var("FF2_RANDOM_SEED").map_or(0, |s| s.parse().unwrap());
    let [
        states,
        complete,
        solvable,
        two_ways,
        overlaps,
        in_walls,
        lost,
        unplayable,
    ] = [(); 8].map(|_| AtomicU64::new(0));
    (0..rooms).into_par_iter().for_each(|n: u64| {
        let mut random = Random((seeds + n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let level = draw_room(&mut random);
        if level.critters.is_empty() {
            return;
        }
        let _repeat = Repeat(seeds + n);
        let level = Arc::new(level);
        let make = match strict {
            true => Rules::strict,
            false => Rules::with_uncounted,
        };
        let rules = make(level.clone()).unwrap();
        let what = format!("room {n} {}", describe(&level));
        assert_eq!(
            rules.start_outcome,
            reference::Room::new(&level).outcome(),
            "{what}"
        );
        if rules.start_outcome != Outcome::Rest {
            return;
        }
        let mut g = explore(&level, &rules);
        // Where something was dragged into a wall or through it, no search goes on.
        let codec = Codec::new(&rules).unwrap();
        let held: Vec<bool> = g.states.iter().map(|s| codec.holds(s)).collect();
        let kept = held.iter().filter(|h| **h).count();
        in_walls.fetch_add((g.states.len() - kept) as u64, Ordering::Relaxed);
        if !held[0] {
            return;
        }
        g.moves
            .retain(|&(from, to, _)| held[from] && to.is_none_or(|to| held[to]));
        g.breaches
            .retain(|&(from, to, _)| held[from] && to.is_none_or(|to| held[to]));
        let odd = g.states.iter().any(|s| !s.odd.is_empty());
        // The proofs in rooms without crabs and snails rest on this.
        let has = |what: fn(Species) -> bool| {
            let mut all = level.objects.iter().filter_map(|o| o.critter);
            all.any(what)
        };
        let may = has(Species::is_crab) || has(|s| s == Species::Snail);
        assert!(
            !odd || may || !rules.start.odd.is_empty(),
            "movers overlap: {what}"
        );
        overlaps.fetch_add(odd as u64, Ordering::Relaxed);
        two_ways.fetch_add(g.two_ways as u64, Ordering::Relaxed);
        states.fetch_add(g.states.len() as u64, Ordering::Relaxed);
        check_codec(&codec, &rules, &g, &held, &what);
        let bounds = apart || level.goal != Goal::Move;
        for all_stars in [false, true].into_iter().filter(|_| bounds) {
            let estimate = Estimate::new(&rules, &codec, all_stars);
            let bound: Vec<u32> = g
                .states
                .iter()
                .zip(&held)
                .map(|(s, h)| {
                    if *h {
                        estimate.of(s, estimate.tag(s))
                    } else {
                        0
                    }
                })
                .collect();
            for &(from, to, _) in &g.moves {
                if let Some(to) = to {
                    assert!(
                        bound[from] <= bound[to].saturating_add(1).min(NEVER),
                        "bound drops from {} to {} at {from}, stars {all_stars}: {what}",
                        bound[from],
                        bound[to],
                    );
                }
            }
            if !g.complete {
                continue;
            }
            let left = distances(&g, all_stars);
            for (k, (&b, &l)) in bound.iter().zip(&left).enumerate() {
                assert!(b <= l, "bound {b} for {l} moves in state {k}: {what}");
            }
        }
        if !g.complete {
            return;
        }
        complete.fetch_add(1, Ordering::Relaxed);

        // The searches accept a solution by such moves, but only by chance.
        let best = distances(&g, true)[0];
        let breaches = std::mem::take(&mut g.breaches);
        g.moves.extend(breaches);
        if distances(&g, true)[0] != best {
            return;
        }
        let estimate = Estimate::new(&rules, &codec, true);
        let finish = Finish {
            estimate: &estimate,
            all_stars: true,
        };
        let aim: &dyn Aim = if bounds { &finish } else { &Blind(true) };
        let limits = if best == NEVER {
            vec![200]
        } else {
            solvable.fetch_add(1, Ordering::Relaxed);
            vec![best - 1, best]
        };
        for max_moves in limits {
            let options = Options {
                max_moves,
                parallel: false,
                ..Options::default()
            };
            let a = Search::new(&rules, &codec, aim).run(&rules.start, &options);
            let options = LayerOptions {
                max_moves,
                threads: 1,
                sizes: Some((1 << 10, 1 << 10)),
                ..LayerOptions::default()
            };
            let layers = LayerSearch::new(&rules, &codec, options).unwrap();
            let b = layers.run(&rules.start, aim).report;
            for (end, name) in [(a.end, "A*"), (b.end, "layers")] {
                if !apart && matches!(end, End::Stopped(_)) {
                    lost.fetch_add(1, Ordering::Relaxed);
                } else if max_moves == best {
                    let End::Found(moves) = end else {
                        panic!("{name}: {end:?}, but {best} moves are enough: {what}");
                    };
                    let check = match strict {
                        true => solution::verify,
                        false => solution::verify_uncounted,
                    };
                    let v = check(&level, &moves).unwrap_or_else(|e| panic!("{name}: {e}, {what}"));
                    assert_eq!((v.moves as u32, v.stars), (best, level.stars()));
                } else {
                    assert_eq!(end, End::Exhausted, "{name} within {max_moves}: {what}");
                }
            }
        }
        // The usual rules try both looks of a snail. So they miss no solution that plays back, and
        // the one they find is a shortest of these if it plays back itself.
        if strict {
            let rules = Rules::new(level.clone()).unwrap();
            let codec = Codec::new(&rules).unwrap();
            let estimate = Estimate::new(&rules, &codec, true);
            let finish = Finish {
                estimate: &estimate,
                all_stars: true,
            };
            let aim: &dyn Aim = if bounds { &finish } else { &Blind(true) };
            let options = Options {
                parallel: false,
                max_moves: 200,
                ..Options::default()
            };
            match Search::new(&rules, &codec, aim)
                .run(&rules.start, &options)
                .end
            {
                End::Found(moves) => {
                    assert!(moves.len() as u32 <= best, "{} moves, {what}", moves.len());
                    match solution::verify(&level, &moves) {
                        Ok(_) => assert_eq!(moves.len() as u32, best, "{what}"),
                        Err(_) => _ = unplayable.fetch_add(1, Ordering::Relaxed),
                    }
                }
                End::Exhausted => assert_eq!(best, NEVER, "{what}"),
                End::Stopped(_) => _ = lost.fetch_add(1, Ordering::Relaxed),
            }
        }
    });
    let [
        states,
        complete,
        solvable,
        two_ways,
        overlaps,
        in_walls,
        lost,
        unplayable,
    ] = [
        states, complete, solvable, two_ways, overlaps, in_walls, lost, unplayable,
    ]
    .map(AtomicU64::into_inner);
    println!(
        "{states} states, {complete} rooms to the end, {solvable} of them can be solved, \
         {two_ways} where the look of a snail matters, {overlaps} where movers overlap, \
         {in_walls} states with something in a wall, {lost} solutions a search could not repeat, {unplayable} the \
         usual rules found that do not play back"
    );
    assert!(
        solvable * 20 > rooms || rooms < 1000,
        "too few rooms that say anything"
    );
}
