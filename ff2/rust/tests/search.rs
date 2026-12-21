//! The searches against a plain breadth-first search that knows no estimates, no packed keys
//! and no equal movers. Only for rooms small enough for it.

use ff2solve::codec::Codec;
use ff2solve::estimate::{Estimate, Fields};
use ff2solve::improve::{FULL, Improver, Mode};
use ff2solve::level::{Dir, load_all};
use ff2solve::physics::{Outcome, Room, Rules, State};
use ff2solve::search::{End, Finish, Options, Reach, Search};
use ff2solve::{solution, store};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

type Key = (Vec<i32>, Vec<u8>, u64, u64);

fn key(s: &State) -> Key {
    // Only what is in the room counts.
    let here = |m: usize| s.placed >> m & 1 != 0;
    let pos = s
        .pos
        .iter()
        .enumerate()
        .map(|(m, &p)| if here(m) { p } else { 0 });
    let stick = s
        .stick
        .iter()
        .enumerate()
        .map(|(m, &d)| if here(m) { d as u8 } else { 0 });
    (pos.collect(), stick.collect(), s.placed, s.stars)
}

/// Depth of every state, and the length of a shortest solution with all stars.
fn breadth_first(rules: &Rules, limit: usize) -> Option<(HashMap<Key, u32>, Vec<State>, u32)> {
    let mut depth = HashMap::from([(key(&rules.start), 0)]);
    let mut states = vec![rules.start.clone()];
    let mut best = None;
    let mut room = Room::new(rules);
    let mut next = 0;
    while next < states.len() {
        let s = states[next].clone();
        next += 1;
        let d = depth[&key(&s)] + 1;
        room.load(&s);
        for c in 0..rules.critters {
            for dir in Dir::ALL {
                match room.step(c, dir) {
                    Outcome::Rest => {
                        depth.entry(key(&room.state)).or_insert_with(|| {
                            states.push(room.state.clone());
                            d
                        });
                    }
                    Outcome::Solved if room.state.stars == 0 && best.is_none() => best = Some(d),
                    _ => {}
                }
                room.undo();
            }
        }
        if states.len() > limit {
            return None;
        }
    }
    Some((depth, states, best?))
}

#[test]
fn searches_agree_with_breadth_first_search() {
    let checked = AtomicUsize::new(0);
    let windows = AtomicUsize::new(0);
    load_all().into_par_iter().for_each(|level| {
        let name = level.name.clone();
        let level = Arc::new(level);
        let rules = Rules::new(level.clone()).unwrap();
        if rules.start_outcome != Outcome::Rest {
            return;
        }
        let Some((depth, states, best)) = breadth_first(&rules, 150_000) else {
            return;
        };
        if level.max_moves.is_some_and(|m| m < best) {
            return;
        }
        checked.fetch_add(1, Ordering::Relaxed);
        let codec = Codec::new(&rules).unwrap();
        let estimate = Estimate::new(&rules, &codec, true);
        let aim = Finish {
            estimate: &estimate,
            all_stars: true,
        };
        for parallel in [false, true] {
            let options = Options {
                parallel,
                ..Options::default()
            };
            let report = Search::new(&rules, &codec, &aim).run(&rules.start, &options);
            let End::Found(moves) = report.end else {
                panic!("{name}: {:?}, but {best} moves are enough", report.end);
            };
            assert_eq!(moves.len() as u32, best, "{name}");
            let v = solution::verify(&level, &moves).unwrap();
            assert_eq!((v.moves as u32, v.stars), (best, level.stars()), "{name}");

            // One move less must be shown to be impossible.
            let options = Options {
                max_moves: best - 1,
                ..options
            };
            let report = Search::new(&rules, &codec, &aim).run(&rules.start, &options);
            assert_eq!((report.end, report.bound), (End::Exhausted, best), "{name}");
        }

        // A weighted search finds some solution, and it is no shorter.
        for weight in [6, 12, 40] {
            let options = Options {
                weight,
                parallel: false,
                ..Options::default()
            };
            let report = Search::new(&rules, &codec, &aim).run(&rules.start, &options);
            let End::Found(moves) = report.end else {
                panic!("{name}: weight {weight}: {:?}", report.end);
            };
            assert!(moves.len() as u32 >= best, "{name}");
            solution::verify(&level, &moves).unwrap();
        }

        // Ways to single states. Equal movers may swap places, so shorter is possible.
        let mut fields = Fields::default();
        let alike = |s: &State| {
            let mut bytes = Vec::new();
            codec.layout(s, &mut bytes);
            (bytes, codec.critters(s))
        };
        let mut nearest: HashMap<_, u32> = HashMap::new();
        for s in &states {
            let d = depth[&key(s)];
            nearest
                .entry(alike(s))
                .and_modify(|n| *n = d.min(*n))
                .or_insert(d);
        }
        for to in states.iter().step_by(states.len() / 25 + 1).skip(1) {
            let estimate = Estimate::toward(&rules, &codec, &mut fields, to);
            let aim = Reach {
                estimate: &estimate,
                to,
            };
            let options = Options {
                parallel: false,
                ..Options::default()
            };
            let report = Search::new(&rules, &codec, &aim).run(&rules.start, &options);
            let End::Found(moves) = report.end else {
                panic!("{name}: no way to a state: {:?}", report.end);
            };
            assert_eq!(
                moves.len() as u32,
                nearest[&alike(to)],
                "{name}: way to a state"
            );
            windows.fetch_add(1, Ordering::Relaxed);
        }
    });
    println!("{checked:?} rooms, {windows:?} windows");
    if !load_all().is_empty() {
        assert!(checked.into_inner() >= 10);
    }
}

/// Starting from a bad solution of a small room, the optimizer has to end up well below it and
/// never with a wrong one.
#[test]
fn improver_shortens_a_detour() {
    let Some(level) = load_all().into_iter().find(|l| l.name == "CrabTutorial1") else {
        return;
    };
    let level = Arc::new(level);
    let rules = Rules::new(level.clone()).unwrap();
    let codec = Codec::new(&rules).unwrap();
    // A wandering solution: random moves, then the shortest way to the end.
    let mut room = Room::new(&rules);
    let mut moves = Vec::new();
    let mut seed = 7u64;
    while moves.len() < 60 {
        seed = ff2solve::codec::mix(seed.wrapping_add(0x9e37));
        let (c, d) = (
            seed as usize % rules.critters,
            Dir::ALL[(seed >> 32) as usize % 4],
        );
        if room.step(c, d) == Outcome::Rest {
            room.commit();
            moves.push((c as u8, d));
        } else {
            room.undo();
        }
    }
    let estimate = Estimate::new(&rules, &codec, true);
    let aim = Finish {
        estimate: &estimate,
        all_stars: true,
    };
    let report = Search::new(&rules, &codec, &aim).run(&room.state, &Options::default());
    let End::Found(rest) = report.end else {
        panic!("{:?}", report.end);
    };
    moves.extend(rest);
    solution::verify(&level, &moves).unwrap();
    let mut improver = Improver::new(&rules, &codec, true);
    let mut path = improver.path(&moves).unwrap();
    let near = Mode {
        same_critters: true,
        near: Some(0),
        weight: 4,
    };
    for mode in [near, FULL] {
        while let Some(p) = improver.pass(&path, mode, 10_000, false) {
            assert!(p.len() < path.len());
            solution::verify(&level, &p.moves).unwrap();
            path = p;
        }
    }
    assert_eq!(path.len(), 59);
}

/// Windows searched are written to a file, and the next improver reads them. A file made for
/// something else, or one to forget, is begun anew.
#[test]
fn improver_remembers_windows() {
    let Some(level) = load_all().into_iter().find(|l| l.name == "CrabTutorial1") else {
        return;
    };
    let moves = store::read(&store::folder(), &level).unwrap().moves;
    let rules = Rules::new(Arc::new(level)).unwrap();
    let codec = Codec::new(&rules).unwrap();
    let file = std::env::temp_dir().join(format!("ff2-windows-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let lines = |kind: &str| {
        let text = std::fs::read_to_string(&file).unwrap();
        text.lines().filter(|l| l.starts_with(kind)).count()
    };

    let mut first = Improver::new(&rules, &codec, true);
    assert_eq!(first.remember(&file, false).unwrap(), "none known");
    let path = first.path(&moves).unwrap();
    // The stored solution is a shortest one: no window has a shorter way.
    assert!(first.pass(&path, FULL, 10_000, false).is_none());
    let proven = lines("P ");
    assert!(proven > 0 && lines("ff2solve windows ") == 1);

    let mut second = Improver::new(&rules, &codec, true);
    let said = second.remember(&file, false).unwrap();
    assert!(said.starts_with(&format!("{proven} windows")), "{said}");
    // Nothing new to write: all windows are known.
    assert!(second.pass(&path, FULL, 10_000, false).is_none());
    assert_eq!(lines("P "), proven);

    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replacen("ff2solve windows 1 ", "ff2solve windows 1 0", 1),
    )
    .unwrap();
    let mut third = Improver::new(&rules, &codec, true);
    assert!(third.remember(&file, false).unwrap().contains("begun anew"));
    assert_eq!(lines(""), 1);

    assert!(third.pass(&path, FULL, 10_000, false).is_none());
    let mut fourth = Improver::new(&rules, &codec, true);
    assert_eq!(fourth.remember(&file, true).unwrap(), "none known");
    assert_eq!(lines(""), 1);
    std::fs::remove_file(&file).unwrap();
}

/// In this room a fatal move can leave an item outside that still counts as placed. Finding the
/// way back from the end must skip such moves instead of packing their state (it once panicked).
#[test]
fn way_back_skips_fatal_moves() {
    let Some(level) = load_all().into_iter().find(|l| l.name == "IceTrap") else {
        return;
    };
    let level = Arc::new(level);
    let rules = Rules::new(level.clone()).unwrap();
    let codec = Codec::new(&rules).unwrap();
    let estimate = Estimate::new(&rules, &codec, true);
    let aim = Finish {
        estimate: &estimate,
        all_stars: true,
    };
    let report = Search::new(&rules, &codec, &aim).run(&rules.start, &Options::default());
    let End::Found(moves) = report.end else {
        panic!("{:?}", report.end);
    };
    let v = solution::verify(&level, &moves).unwrap();
    assert_eq!((v.moves, v.stars), (60, level.stars()));
}

/// The growth per move of f is measured over at least 4 moves and a factor of 8.
#[test]
fn growth_needs_a_long_enough_run() {
    use ff2solve::search::growth;
    assert_eq!(growth(&[]), 0.0);
    // Doubling with every move: an eighth is 3 moves back, so it is measured over 4.
    let doubling: Vec<(u32, u64)> = (10..20).map(|f| (f, 1 << (f - 10))).collect();
    assert!((growth(&doubling) - 2.0).abs() < 1e-9);
    // A run of only 3 moves is too short.
    assert_eq!(growth(&[(10, 1), (11, 8), (12, 64), (13, 512)]), 0.0);
    // Never eight times smaller: unknown.
    assert_eq!(growth(&[(10, 100), (11, 150), (12, 200)]), 0.0);
}

/// Only the hash tables about to double count towards the memory a search needs next.
#[test]
fn only_tables_near_full_grow() {
    use ff2solve::search::table_growth;
    // 63 partitions have doubled already, the last one is about to: it alone grows, by its size.
    let mut partitions = vec![(6_700_000, 1 << 24); 63];
    partitions.push((6_710_000, 1 << 23));
    assert_eq!(table_growth(partitions.into_iter(), 1 << 17, 0), 4 << 23);
    // One of them about to double: all of its size will.
    let mut partitions = vec![(800, 1024); 3];
    partitions.push((820, 1024));
    assert_eq!(table_growth(partitions.into_iter(), 64, 0), 4 * 4096);
    // None near full: nothing grows.
    assert_eq!(table_growth([(100, 1024)].into_iter(), 64, 13), 0);
    // The states the old table would still take, up to 960, must fit as well.
    assert_eq!(
        table_growth([(820, 1024)].into_iter(), 64, 13),
        4096 + 140 * 13
    );
}

/// Without memory for bigger hash tables a search fills the ones it has: it proves the same as with
/// memory, or ends for want of memory when they are full.
#[test]
fn search_without_memory_for_bigger_tables_fills_them() {
    use ff2solve::memory::{GB, MemoryGuard, MemorySample};
    const SLOTS: u64 = 1 << 23;
    // So many slots take 32 MB. Twice as many need 32 MB more, and only 20 MB are free.
    let short = || MemorySample {
        available_physical: GB + (20 << 20),
        total_physical: 8 * GB,
        available_commit: 8 * GB,
        private_bytes: 0,
        working_set: 0,
    };
    let Some(level) = load_all().into_iter().find(|l| l.number == Some(45)) else {
        return;
    };
    let rules = Rules::new(Arc::new(level)).unwrap();
    let codec = Codec::new(&rules).unwrap();
    let estimate = Estimate::new(&rules, &codec, true);
    let aim = Finish {
        estimate: &estimate,
        all_stars: true,
    };
    let search = Search::new(&rules, &codec, &aim);
    let guard = MemoryGuard::fixed_with(8 * GB, Box::new(short));
    let run = |max_moves, guard| {
        let options = Options {
            max_moves,
            guard,
            ..Options::default()
        };
        search.run(&rules.start, &options)
    };
    // Every state within 148 moves: 83 % of the slots.
    let (free, tight) = (run(148, None), run(148, Some(&guard)));
    assert_eq!((&free.end, free.bound), (&End::Exhausted, 149));
    assert_eq!((&tight.end, tight.bound), (&End::Exhausted, 149));
    assert_eq!(tight.progress.states, free.progress.states);
    assert_eq!(tight.progress.expanded, free.progress.expanded);
    assert!(tight.progress.states > SLOTS / 5 * 4);
    assert!(tight.progress.bytes + (30 << 20) < free.progress.bytes);
    // Within 150 moves they would take 99 %: too many.
    let tight = run(150, Some(&guard));
    assert_eq!(tight.end, End::Stopped("memory"));
    assert!(tight.progress.states > SLOTS / 100 * 85 && tight.progress.states < SLOTS / 16 * 15);
}
