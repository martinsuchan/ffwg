//! The search by layers against a plain search and against A*: the same states in every layer, the
//! same lengths and proofs. Equal lengths alone would not show a few lost states.
//! Most of it needs the exported rooms; without them there is little to check.

mod common;

use common::{Random, describe, random_room};
use ff2solve::codec::Codec;
use ff2solve::estimate::{Estimate, NEVER};
use ff2solve::layers::{LayerOptions, LayerReport, LayerSearch};
use ff2solve::level::{Dir, Level, load_all};
use ff2solve::physics::{Outcome, Room, Rules, State};
use ff2solve::search::{End, Finish, Options, Search};
use ff2solve::{solution, store};
use rayon::prelude::*;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// States in every layer of a search within `max_moves` that drops what the estimate says is too
/// long, and the length of a shortest solution. `None` if there are more than `most` states.
fn plain(
    rules: &Rules,
    codec: &Codec,
    estimate: &Estimate,
    max_moves: u32,
    most: usize,
) -> Option<(Vec<u64>, Option<u32>)> {
    let key = |s: &State| {
        let mut layout = Vec::new();
        codec.layout(s, &mut layout);
        (layout, codec.critters(s))
    };
    let keep = |s: &State, moves: u32| {
        let e = estimate.of(s, estimate.tag(s));
        e != NEVER && moves + e <= max_moves
    };
    let mut layers = Vec::new();
    let mut known = HashSet::from([key(&rules.start)]);
    let mut layer = vec![rules.start.clone()];
    layer.retain(|s| keep(s, 0));
    while !layer.is_empty() {
        layers.push(layer.len() as u64);
        let moves = layers.len() as u32;
        if moves > max_moves {
            break;
        }
        let mut next = Vec::new();
        let mut solved = false;
        for s in &layer {
            let mut room = Room::new(rules);
            room.load(s);
            for c in 0..rules.critters {
                for d in Dir::ALL {
                    room.results(c, d, |room, outcome| match outcome {
                        Outcome::Solved if room.state.stars == 0 => solved = true,
                        Outcome::Rest
                            if keep(&room.state, moves) && known.insert(key(&room.state)) =>
                        {
                            next.push(room.state.clone());
                        }
                        _ => {}
                    });
                    if solved {
                        return Some((layers, Some(moves)));
                    }
                }
            }
        }
        if known.len() > most {
            return None;
        }
        layer = next;
    }
    Some((layers, None))
}

fn checked(level: &Level, r: &LayerReport, shortest: Option<u32>, max_moves: u32, what: &str) {
    let end = &r.report.end;
    match shortest {
        None => assert_eq!(
            (end, r.report.bound),
            (&End::Exhausted, max_moves + 1),
            "{what}"
        ),
        Some(n) => {
            let End::Found(moves) = end else {
                panic!("{what}: {end:?}, but {n} moves are enough");
            };
            let v = solution::verify(level, moves).unwrap();
            assert_eq!((v.moves as u32, v.stars), (n, level.stars()), "{what}");
            assert_eq!(r.report.bound, n, "{what}");
        }
    }
}

#[test]
fn every_layer_has_the_states_of_a_plain_search() {
    let rooms = AtomicUsize::new(0);
    load_all().into_par_iter().for_each(|level| {
        let level = Arc::new(level);
        let rules = Rules::new(level.clone()).unwrap();
        if rules.start_outcome != Outcome::Rest {
            return;
        }
        let best = store::read(&store::folder(), &level).unwrap();
        if !best.proven(&level) || best.effort.is_none_or(|e| e.stored > 100_000) {
            return;
        }
        let best = best.moves.len() as u32;
        let codec = Codec::new(&rules).unwrap();
        let estimate = Estimate::new(&rules, &codec, true);
        let aim = Finish {
            estimate: &estimate,
            all_stars: true,
        };
        for max_moves in [best - 1, best, best + 3] {
            let what = format!("{} within {max_moves}", level.name);
            let Some((layers, shortest)) = plain(&rules, &codec, &estimate, max_moves, 300_000)
            else {
                continue;
            };
            assert_eq!(shortest, (max_moves >= best).then_some(best), "{what}");
            rooms.fetch_add(1, Ordering::Relaxed);
            // Tables that grow, that overflow, and that are far too small.
            for (threads, sizes) in [
                (1, (1 << 10, 1 << 30)),
                (1, (1 << 12, 1 << 12)),
                (3, (1 << 10, 1 << 14)),
                (4, (1 << 20, 1 << 20)),
            ] {
                for (tracked, forget) in [(false, false), (true, false), (true, true)] {
                    let options = LayerOptions {
                        max_moves,
                        threads,
                        sizes: Some(sizes),
                        tracked,
                        forget,
                        ..LayerOptions::default()
                    };
                    let search = LayerSearch::new(&rules, &codec, options).unwrap();
                    let r = search.run(&rules.start, &aim);
                    let what = format!("{what}, {threads} threads, {sizes:?}, {tracked} {forget}");
                    checked(&level, &r, shortest, max_moves, &what);
                    if tracked || shortest.is_none() {
                        assert_eq!(r.layers.len(), layers.len(), "{what}");
                        let same = r.layers.iter().zip(&layers);
                        if forget {
                            assert!(same.clone().all(|(a, b)| a >= b), "{what}");
                        } else {
                            assert_eq!(r.layers, layers, "{what}");
                            let (some, all) = (r.report.progress.expanded, layers.iter().sum());
                            // Once one thread has the solution, the others need not finish.
                            assert!(some == all || some < all && shortest.is_some(), "{what}");
                        }
                    }
                }
            }
        }
    });
    if !load_all().is_empty() {
        let rooms = rooms.into_inner();
        println!("{rooms} searches compared");
        assert!(rooms >= 20);
    }
}

/// Rooms unlike the game's, for one with two equal fish: they swap their numbers in a packed state.
#[test]
fn every_layer_in_random_rooms() {
    let (rooms, twins) = (AtomicUsize::new(0), AtomicUsize::new(0));
    (0..3000).into_par_iter().for_each(|n: u64| {
        let level = Arc::new(random_room(&mut Random((n + 1) << 32)));
        if level.critters.is_empty() {
            return;
        }
        let rules = Rules::new(level.clone()).unwrap();
        if rules.start_outcome != Outcome::Rest {
            return;
        }
        let codec = Codec::new(&rules).unwrap();
        let estimate = Estimate::new(&rules, &codec, true);
        let aim = Finish {
            estimate: &estimate,
            all_stars: true,
        };
        let max_moves = 25;
        let Some((layers, shortest)) = plain(&rules, &codec, &estimate, max_moves, 5_000) else {
            return;
        };
        let options = LayerOptions {
            max_moves,
            threads: 1,
            sizes: Some((1 << 10, 1 << 14)),
            tracked: true,
            ..LayerOptions::default()
        };
        let search = LayerSearch::new(&rules, &codec, options).unwrap();
        let r = search.run(&rules.start, &aim);
        let what = format!("room {n} {}", describe(&level));
        checked(&level, &r, shortest, max_moves, &what);
        assert_eq!(r.layers, layers, "{what}");
        rooms.fetch_add(1, Ordering::Relaxed);
        let equal = |c| rules.is_fish(c) && codec.equal_to(c).count() > 1;
        twins.fetch_add((0..rules.critters).any(equal) as usize, Ordering::Relaxed);
    });
    let (rooms, twins) = (rooms.into_inner(), twins.into_inner());
    println!("{rooms} rooms, {twins} with equal fish");
    assert!(rooms > 1000 && twins > 20);
}

#[test]
fn it_keeps_the_states_that_a_star_does() {
    let mut rooms = 0;
    for level in load_all() {
        let best = store::read(&store::folder(), &level).unwrap();
        // The larger ones take too long for a test.
        let few = |e: store::Effort| (100_000..2_500_000).contains(&e.stored);
        if !best.proven(&level) || !best.effort.is_some_and(few) {
            continue;
        }
        let best = best.moves.len() as u32;
        let level = Arc::new(level);
        let rules = Rules::new(level.clone()).unwrap();
        let codec = Codec::new(&rules).unwrap();
        let estimate = Estimate::new(&rules, &codec, true);
        let aim = Finish {
            estimate: &estimate,
            all_stars: true,
        };
        let name = &level.name;
        let options = Options {
            max_moves: best - 1,
            ..Options::default()
        };
        let a = Search::new(&rules, &codec, &aim).run(&rules.start, &options);
        assert_eq!((a.end, a.bound), (End::Exhausted, best), "{name}");
        for max_moves in [best - 1, best] {
            let options = LayerOptions {
                max_moves,
                ..LayerOptions::default()
            };
            let search = LayerSearch::new(&rules, &codec, options).unwrap();
            let r = search.run(&rules.start, &aim);
            let shortest = (max_moves == best).then_some(best);
            checked(&level, &r, shortest, max_moves, name);
            if shortest.is_none() {
                // What is left at the bound is stored, but only A* expands it.
                let late = r.layers.get(max_moves as usize).unwrap_or(&0);
                let (p, q) = (r.report.progress, a.progress);
                assert_eq!(p.states, q.states, "{name}");
                assert_eq!(p.expanded + late, q.expanded, "{name}");
                assert!((r.report.growth - a.growth).abs() < 1e-9, "{name}");
            }
        }
        rooms += 1;
    }
    if rooms > 0 {
        println!("{rooms} rooms");
        assert!(rooms >= 5);
    }
}
