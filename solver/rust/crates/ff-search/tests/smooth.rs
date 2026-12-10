//! Port of `SmoothTests.cs`: [`SolutionSmoother`] (solver/docs/031) reorders a
//! solution's moves without making it longer: the game's original moves where they
//! fit, elsewhere fewer fish switches.

use std::sync::Arc;

use ff_physics::{Corpus, Level, Room, SolutionValidator};
use ff_search::solution_smoother::SolutionSmoother;
use ff_testkit::{Trial, case, corpus, run};

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for level in improved_levels() {
        trials.push(case(format!("SmoothTests::Smoothing_KeepsTheSolution_AndIsIdempotent::{level}"), move || {
            smoothing_keeps_the_solution_and_is_idempotent(&level)
        }));
    }

    trials.push(case(
        "SmoothTests::IdenticalItemsThatTradedPlaces_StillMatchTheOriginal",
        identical_items_that_traded_places_still_match_the_original,
    ));
    for level in ["hole", "barrel", "duckie", "cannons"] {
        trials.push(case(format!("SmoothTests::AnOriginal_AgainstItself_IsUnchanged::{level}"), move || {
            an_original_against_itself_is_unchanged(level)
        }));
    }
    for level in ["hole", "barrel", "map", "linux", "start"] {
        trials.push(case(format!("SmoothTests::AnInterleavedStretch_IsRegrouped::{level}"), move || {
            an_interleaved_stretch_is_regrouped(level)
        }));
    }

    run(trials);
}

/// The levels whose original a shorter solution replaced (legacy/solution/old).
fn improved_levels() -> Vec<String> {
    let c = corpus();
    let old_dir = c.solutions_dir().join(Corpus::ORIGINAL_SOLUTIONS_FOLDER);
    c.level_names().unwrap().iter().filter(|l| old_dir.join(format!("{l}.lua")).is_file()).cloned().collect()
}

fn level(name: &str) -> Arc<Level> {
    Arc::new(corpus().load_level(name).unwrap())
}

/// C# `TestCorpus.Solution`: the game's own solution (old/ where a shorter one replaced it).
fn original(name: &str) -> String {
    corpus().try_read_original_solution(name).unwrap_or_else(|| panic!("no reference solution for {name}"))
}

fn solves(name: &str, moves: &str) -> bool {
    let mut room = Room::new(level(name)).unwrap();
    SolutionValidator::validate(&mut room, moves).solved
}

/// On every improved solution: the result still solves the level, is no longer,
/// takes over no fewer of the original's moves, passes through no fewer of its
/// states, and with those equal switches fish no more often. A second run changes
/// nothing.
fn smoothing_keeps_the_solution_and_is_idempotent(name: &str) {
    let moves = corpus().try_read_solution(name).unwrap();
    let original = original(name);
    let mut smoother = SolutionSmoother::new(&level(name)).unwrap();

    let r = smoother.smooth(&moves, Some(&original)).unwrap();

    assert!(solves(name, &r.moves), "{name}: no longer solves");
    assert!(r.moves.len() <= moves.len(), "{name}: longer");
    assert!(r.reference_moves_after >= r.reference_moves_before, "{name}: fewer original moves");
    assert!(r.shared_states_after >= r.shared_states_before, "{name}: fewer shared states");
    if r.shared_states_after == r.shared_states_before && r.reference_moves_after == r.reference_moves_before {
        assert!(r.switches_after <= r.switches_before, "{name}: more fish switches");
    }

    let again = smoother.smooth(&r.moves, Some(&original)).unwrap();
    assert_eq!(r.moves, again.moves, "{name}: a second run changed it");
}

/// map: from move 463 on, our solution and the original move identical items into
/// each other's places, so with plain keys they share no state after it and only
/// 22% of the moves could come from the original. Merging identical items in the
/// keys (as A* does, docs/022) matches the two again.
fn identical_items_that_traded_places_still_match_the_original() {
    let moves = corpus().try_read_solution("map").unwrap();
    let r = SolutionSmoother::new(&level("map")).unwrap().smooth(&moves, Some(&original("map"))).unwrap();

    assert!(r.reference_moves_after as f64 / r.moves.len() as f64 > 0.7, "map: too few original moves");
    assert!(r.shared_states_after > 1400, "map: too few shared states");
}

/// The game's own solutions, smoothed against themselves, stay exactly as they are.
fn an_original_against_itself_is_unchanged(name: &str) {
    let original = original(name);
    let r = SolutionSmoother::new(&level(name)).unwrap().smooth(&original, Some(&original)).unwrap();
    assert_eq!(original, r.moves);
    assert_eq!(original.len(), r.reference_moves_after);
}

/// Interleave a run of one fish with the next run of the other (AAA bbb ->
/// AbAbAb) somewhere the room still lets it play out. Smoothing against the
/// original restores the original exactly (step 1); without a reference, the fish
/// switches go back down to at most the original's (step 2).
fn an_interleaved_stretch_is_regrouped(name: &str) {
    let original = original(name);
    let scrambled = first_valid_interleave(name, &original)
        .unwrap_or_else(|| panic!("{name}: no stretch where two runs interleave and still solve"));
    assert!(SolutionSmoother::switches(&scrambled) > SolutionSmoother::switches(&original));

    let mut smoother = SolutionSmoother::new(&level(name)).unwrap();
    assert_eq!(
        original,
        smoother.smooth(&scrambled, Some(&original)).unwrap().moves,
        "{name}: step 1 did not restore the original"
    );

    let free = smoother.smooth(&scrambled, None).unwrap();
    assert!(solves(name, &free.moves));
    assert!(free.switches_after <= SolutionSmoother::switches(&original), "{name}: still interleaved");
}

fn first_valid_interleave(name: &str, moves: &str) -> Option<String> {
    let mut room = Room::new(level(name)).unwrap();
    let m: Vec<char> = moves.chars().collect();
    let mut i = 0;
    while i < m.len() {
        let a = i;
        let r1 = run_end(&m, a);
        if r1 >= m.len() {
            break;
        }

        let r2 = run_end(&m, r1);
        let k = (r1 - a).min(r2 - r1).min(5);
        if k >= 3 {
            // The last k moves of the first run with the first k of the second.
            let mut mixed = String::new();
            for t in 0..k {
                mixed.push(m[r1 - k + t]);
                mixed.push(m[r1 + t]);
            }

            let candidate = format!("{}{}{}", &moves[..r1 - k], mixed, &moves[r1 + k..]);
            if candidate != moves
                && SolutionValidator::validate(&mut room, &candidate).solved
                && key_after(&mut room, &candidate, r1 + k) == key_after(&mut room, moves, r1 + k)
            {
                return Some(candidate);
            }
        }

        i = r1;
    }

    None
}

fn key_after(room: &mut Room, moves: &str, count: usize) -> Vec<u8> {
    room.reset();
    for c in moves.chars().take(count) {
        room.apply_move(c);
    }

    let mut key = vec![0u8; room.state_key_size()];
    room.write_state_key(&mut key);
    key
}

fn run_end(moves: &[char], start: usize) -> usize {
    let mut e = start + 1;
    while e < moves.len() && moves[e].is_uppercase() == moves[start].is_uppercase() {
        e += 1;
    }

    e
}
