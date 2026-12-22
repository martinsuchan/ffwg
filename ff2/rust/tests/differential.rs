//! The fast physics must agree with the literal port on every move. Random walks from the
//! start of every room and, if a profile was extracted, from places along its solutions.
//! FF2_WALK_STEPS sets the steps per room (default 2,000).

mod common;

use common::{Random, compare, looks_right, same_grid, state_of};
use ff2solve::level::{Dir, Level, ff2_root, load_all};
use ff2solve::{physics, reference};
use reference::Outcome;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn walk(level: Level, solution: Option<&str>, steps: usize) -> Result<(), String> {
    let name = level.name.clone();
    let level = Arc::new(level);
    let rules = physics::Rules::new(level.clone())?;
    let mut fast = physics::Room::new(&rules);

    // Places to start from.
    let mut starts = vec![reference::Room::new(&level)];
    if let Some(s) = solution {
        let mut room = starts[0].clone();
        let moves: Vec<char> = s.chars().collect();
        let every = (moves.len() / 2 / 40).max(1);
        for (k, m) in moves.chunks(2).enumerate() {
            let dir = Dir::from_letter(m[1]).unwrap();
            if room.step(m[0].to_digit(10).unwrap() as usize, dir) != Outcome::Rest {
                break;
            }
            if k % every == 0 {
                starts.push(room.clone());
            }
        }
    }
    let mut random = Random(
        0x9e3779b97f4a7c15
            ^ name
                .bytes()
                .fold(7, |h: u64, b| h.wrapping_mul(31) + b as u64),
    );
    let mut done = 0;
    while done < steps {
        let mut slow = starts[random.below(starts.len())].clone();
        // The move limit of Ubercritter is the solver's business, not of the fast physics.
        slow.moves = 0;
        fast.load(&state_of(&rules, &slow));
        let mut trail = String::new();
        let (mut critter, mut dir) = (0, Dir::Left);
        for _ in 0..60 {
            if random.below(3) == 0 {
                critter = random.below(level.critters.len());
                dir = Dir::ALL[random.below(4)];
            }
            slow.forget_falls();
            fast.looks = looks_right(&level, &slow);
            let a = slow.step(critter, dir);
            let b = fast.step(critter, dir);
            trail += &format!("{critter}{} ", dir.letter());
            done += 1;
            if a != b {
                return Err(format!("{name}: {a:?} / {b:?} after {trail}"));
            }
            match a {
                Outcome::Blocked => {
                    if let Some(e) = compare(&slow, &fast) {
                        return Err(format!("{name}: {e} after blocked {trail}"));
                    }
                    // A crab that tried in vain can have changed the odd cells.
                    fast.commit();
                    critter = random.below(level.critters.len());
                    dir = Dir::ALL[random.below(4)];
                }
                Outcome::Rest => {
                    if let Some(e) = compare(&slow, &fast) {
                        return Err(format!("{name}: {e} after {trail}"));
                    }
                    // Undo must restore the room exactly; then take the step for good.
                    let after = fast.state.clone();
                    let before = fast.base().clone();
                    fast.undo();
                    assert!(fast.state.placed == before.placed && fast.state.stars == before.stars);
                    same_grid(&rules, &fast, "undo")?;
                    fast.step(critter, dir);
                    assert!(fast.state == after, "{name}: undo");
                    fast.commit();
                }
                Outcome::Solved | Outcome::Lost => {
                    fast.undo();
                    same_grid(&rules, &fast, &format!("undo after {a:?}, {trail}"))?;
                    break;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn fast_physics_matches_reference() {
    let levels = load_all();
    if levels.is_empty() {
        eprintln!("skipped: no levels");
        return;
    }
    let steps = std::env::var("FF2_WALK_STEPS").map_or(2000, |s| s.parse().unwrap());
    let text = std::fs::read_to_string(ff2_root().join("tests-data/profile-solutions.json"));
    let stored: HashMap<String, serde_json::Value> =
        text.map_or(HashMap::new(), |t| serde_json::from_str(&t).unwrap());
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let errors: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut errors = Vec::new();
                    while let Some(level) = levels.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let solution = stored.get(&level.name).and_then(|s| s["solution"].as_str());
                        errors.extend(walk(level.clone(), solution, steps).err());
                    }
                    errors
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect()
    });
    for e in &errors {
        println!("{e}");
    }
    assert!(errors.is_empty(), "{} rooms differ", errors.len());
}
