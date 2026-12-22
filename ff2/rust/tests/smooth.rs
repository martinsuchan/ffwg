//! Solutions put in a better order: the same moves, the same length, and still solutions.

mod common;

use common::{Random, describe, overlapping_room, random_room};
use ff2solve::codec::Codec;
use ff2solve::estimate::Estimate;
use ff2solve::level::load_all;
use ff2solve::physics::Rules;
use ff2solve::reference::{Outcome, Room};
use ff2solve::search::{End, Finish, Options, Search};
use ff2solve::smooth::{measure, smooth};
use ff2solve::solution::{self, Move};
use ff2solve::store;
use rayon::prelude::*;
use std::sync::Arc;

fn sorted(moves: &[Move]) -> Vec<(u8, u8)> {
    let mut out: Vec<_> = moves.iter().map(|m| (m.0, m.1 as u8)).collect();
    out.sort();
    out
}

/// The best measure over all orders of the moves left that solve the room with `stars` left.
fn best_order(
    room: &Room,
    left: &mut Vec<Move>,
    done: &mut Vec<Move>,
    stars: usize,
    best: &mut Option<(usize, usize)>,
) {
    for k in 0..left.len() {
        if left[..k].contains(&left[k]) {
            continue;
        }
        let m = left.remove(k);
        done.push(m);
        let so_far = measure(done);
        if best.is_none_or(|b| so_far < b) {
            let mut next = room.clone();
            match next.step(m.0 as usize, m.1) {
                Outcome::Rest if !left.is_empty() => best_order(&next, left, done, stars, best),
                Outcome::Solved if left.is_empty() && next.stars_left() == stars => {
                    *best = Some(so_far)
                }
                _ => {}
            }
        }
        done.pop();
        left.insert(k, m);
    }
}

/// In small random rooms, against every order there is, by the literal rules.
#[test]
fn short_solutions_get_the_best_order() {
    let one = |seed: u64| -> (usize, usize) {
        let mut r = Random(seed * 0x9e37_79b9 + 1);
        let level = match seed % 2 {
            0 => random_room(&mut r),
            _ => overlapping_room(&mut r),
        };
        if level.critters.is_empty() {
            return (0, 0);
        }
        let rules = Rules::strict(Arc::new(level.clone())).unwrap();
        let codec = Codec::new(&rules).unwrap();
        let estimate = Estimate::new(&rules, &codec, true);
        let aim = Finish {
            estimate: &estimate,
            all_stars: true,
        };
        let options = Options {
            max_moves: 8,
            max_states: 20_000,
            parallel: false,
            ..Options::default()
        };
        let search = Search::new(&rules, &codec, &aim);
        let End::Found(moves) = search.run(&rules.start, &options).end else {
            return (0, 0);
        };
        if solution::verify(&level, &moves).is_err() || moves.len() < 3 {
            return (0, 0);
        }
        let new = smooth(&rules, &moves).unwrap();
        let text = || format!("seed {seed}\n{}", describe(&level));
        assert_eq!(sorted(&new), sorted(&moves), "{}", text());
        solution::verify(&level, &new).unwrap_or_else(|e| panic!("{e}, {}", text()));
        let mut best = None;
        best_order(
            &Room::new(&level),
            &mut moves.clone(),
            &mut Vec::new(),
            0,
            &mut best,
        );
        assert_eq!(Some(measure(&new)), best, "{}", text());
        (1, (measure(&new) < measure(&moves)) as usize)
    };
    let add = |a: (usize, usize), b: (usize, usize)| (a.0 + b.0, a.1 + b.1);
    let (rooms, better) = (0..20_000u64)
        .into_par_iter()
        .map(one)
        .reduce(|| (0, 0), add);
    println!("{rooms} solutions, {better} with a better order");
    assert!(rooms > 300 && better > 50, "{rooms} {better}");
}

/// In the rooms of the game: the stored solutions, which are smooth or not. Smoothing twice does
/// no more than once.
#[test]
fn stored_solutions_stay_solutions() {
    let short = |r: &store::Record| (1..=200).contains(&r.moves.len());
    let rooms: Vec<_> = (load_all().into_iter())
        .map(|l| (store::read(&store::folder(), &l).unwrap(), l))
        .filter(|(r, _)| short(r))
        .collect();
    rooms.into_par_iter().for_each(|(r, level)| {
        let name = level.name.clone();
        let rules = Rules::strict(Arc::new(level.clone())).unwrap();
        let once = smooth(&rules, &r.moves).unwrap();
        let v = solution::verify(&level, &once).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((v.moves, v.stars), (r.moves.len(), r.stars), "{name}");
        assert_eq!(sorted(&once), sorted(&r.moves), "{name}");
        assert!(measure(&once) <= measure(&r.moves), "{name}");
        assert_eq!(smooth(&rules, &once).unwrap(), once, "{name}: twice");
    });
}

#[test]
fn what_does_not_solve_the_room_is_refused() {
    let level = Arc::new(common::corridor());
    let rules = Rules::strict(level).unwrap();
    let smooth = |text: &str| smooth(&rules, &solution::parse(text).unwrap());
    assert!(smooth("0R").is_err());
    assert!(smooth("0RRRRR").is_err());
    let one = solution::parse("0LRRRRR").unwrap();
    assert_eq!(smooth("0RLRRRR").unwrap(), one, "fewer turns");
}
