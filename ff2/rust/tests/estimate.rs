//! The estimate must never exceed the moves really needed, and must not drop by more than one
//! per move (A* relies on both). Checked along the stored solutions and on random moves from
//! their states, for finishing the room and for reaching a later state. Also: every state
//! survives packing into a key.

use ff2solve::codec::Codec;
use ff2solve::estimate::{Estimate, Fields, NEVER};
use ff2solve::level::{Dir, Goal, ff2_root, load_all};
use ff2solve::physics::{Outcome, Room, Rules, State};
use ff2solve::{solution, store};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

fn check(level: ff2solve::level::Level, text: &str) {
    let name = level.name.clone();
    let rules = Rules::with_uncounted(Arc::new(level)).unwrap();
    let codec = Codec::new(&rules).unwrap();
    let moves = solution::parse(text).unwrap();
    let mut room = Room::new(&rules);
    let mut states = vec![room.state.clone()];
    for &(c, d) in &moves {
        match room.step(c as usize, d) {
            Outcome::Rest => states.push(room.state.clone()),
            Outcome::Solved => break,
            o => panic!("{name}: {o:?}"),
        }
        room.commit();
    }
    let total = states.len();
    let end = room.state.stars;

    // Packing: decoding and encoding again gives the same key, and a room loaded from it
    // behaves the same.
    let (mut bytes, mut again) = (Vec::new(), Vec::new());
    let mut unpacked = rules.start.clone();
    let mut numbers = HashMap::new();
    for s in &states {
        codec.layout(s, &mut bytes);
        let critters = codec.critters(s);
        codec.place_layout(&bytes, &mut unpacked);
        codec.place_critters(critters, &mut unpacked);
        codec.place_odd(&bytes, &mut unpacked);
        codec.layout(&unpacked, &mut again);
        assert!(
            again == bytes && codec.critters(&unpacked) == critters,
            "{name}: key"
        );
        assert_eq!(
            unpacked.placed.count_ones(),
            s.placed.count_ones(),
            "{name}"
        );
        // So does the number of the critters, which is the same for the same key only.
        if let Some(space) = codec.critter_space() {
            let number = codec.critter_number(s);
            assert!(number < space, "{name}: number");
            let mut other = rules.start.clone();
            codec.place_critter_number(number, &mut other);
            assert_eq!(codec.critters(&other), critters, "{name}: number");
            assert_eq!(*numbers.entry(number).or_insert(critters), critters);
        }
    }

    let consistent = |e: &Estimate, s: &State, room: &mut Room| {
        let here = e.of(s, e.tag(s));
        room.load(s);
        for c in 0..rules.critters {
            for d in Dir::ALL {
                room.results(c, d, |room, outcome| {
                    if outcome != Outcome::Rest {
                        return;
                    }
                    let there = e.of(&room.state, e.tag(&room.state));
                    if here != NEVER && there + 1 < here {
                        let parts = |s: &State, m: usize| {
                            (m, e.part(s, m), (rules.x(s.pos[m]), rules.y(s.pos[m])))
                        };
                        let changed: Vec<_> = (0..rules.movers.len())
                            .filter(|&m| parts(s, m) != parts(&room.state, m))
                            .map(|m| (parts(s, m), parts(&room.state, m)))
                            .collect();
                        panic!(
                            "{name}: {here} to {there} by {c}{d:?}, stars {:b}, changed {changed:?}",
                            s.stars
                        );
                    }
                    assert!(here != NEVER || there == NEVER, "{name}: back from never");
                });
            }
        }
    };
    for all in [false, true] {
        if all && end != 0 {
            continue;
        }
        let e = Estimate::new(&rules, &codec, all);
        for (k, s) in states.iter().enumerate() {
            let h = e.of(s, e.tag(s));
            assert!(
                h as usize <= total - k,
                "{name}: estimate {h} with {} moves left",
                total - k
            );
            consistent(&e, s, &mut room);
        }
    }
    let mut fields = Fields::default();
    for to in (0..total).step_by(total / 12 + 1) {
        let e = Estimate::toward(&rules, &codec, &mut fields, &states[to]);
        for (k, s) in states
            .iter()
            .enumerate()
            .take(to + 1)
            .skip(to.saturating_sub(40))
        {
            let h = e.of(s, e.tag(s));
            assert!(h as usize <= to - k, "{name}: {h} from {k} to {to}");
            consistent(&e, s, &mut room);
        }
    }
}

#[test]
fn estimate_is_admissible_and_consistent() {
    let path = ff2_root().join("tests-data/profile-solutions.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        eprintln!("skipped: no profile solutions");
        return;
    };
    let stored: HashMap<String, serde_json::Value> = serde_json::from_str(&text).unwrap();
    load_all().into_par_iter().for_each(|level| {
        if let Some(s) = stored.get(&level.name).and_then(|s| s["solution"].as_str()) {
            check(level, s);
        }
    });
}

/// Rooms where an object has to be moved have a bound of their own, so they are checked along our
/// solutions too, which end otherwise than those of the profile.
#[test]
fn estimate_fits_our_solutions_in_rooms_with_an_object_to_be_moved() {
    let levels = load_all().into_par_iter();
    levels.filter(|l| l.goal == Goal::Move).for_each(|level| {
        let known = store::read(&store::folder(), &level).unwrap();
        if known.complete(&level) {
            check(level, &solution::format(&known.moves));
        }
    });
}
