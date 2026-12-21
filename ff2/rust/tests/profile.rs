//! Replays the solutions stored in a player's profile (ff2/tools/extract_solutions.py). They
//! were accepted by the game itself, so each must be solved here with the same stars.
//! Skipped without the game data.

use ff2solve::level::{Dir, Goal, Level, ff2_root, load_all};
use ff2solve::reference::{Outcome, Room};
use std::collections::HashMap;

#[derive(serde::Deserialize)]
struct Stored {
    stars: usize,
    solution: String,
}

fn replay(level: &Level, s: &Stored) -> Result<(), String> {
    let mut room = Room::new(level);
    let moves: Vec<char> = s.solution.chars().collect();
    let total = moves.len() / 2;
    for (k, m) in moves.chunks(2).enumerate() {
        let critter = m[0].to_digit(10).unwrap() as usize;
        let dir = Dir::from_letter(m[1]).unwrap();
        match room.step(critter, dir) {
            Outcome::Rest => {}
            // Moves made while the room was already closing were recorded as well.
            Outcome::Solved if k + 1 == total || k + 2 == total && level.goal != Goal::Standard => {
                let got = level.stars() - room.stars_left();
                return if got == s.stars {
                    Ok(())
                } else {
                    Err(format!(
                        "solved with {got} stars, the game says {}",
                        s.stars
                    ))
                };
            }
            o => {
                return Err(format!(
                    "move {} of {total} ({}{}): {o:?}",
                    k + 1,
                    m[0],
                    m[1]
                ));
            }
        }
    }
    Err("not solved at the end".into())
}

#[test]
fn profile_solutions_replay() {
    let path = ff2_root().join("tests-data/profile-solutions.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        eprintln!("skipped: no profile solutions");
        return;
    };
    let stored: HashMap<String, Stored> = serde_json::from_str(&text).unwrap();
    let (mut ok, mut bad) = (0, 0);
    for level in load_all() {
        let Some(s) = stored.get(&level.name) else {
            continue;
        };
        match replay(&level, s) {
            Ok(()) => ok += 1,
            Err(e) => {
                bad += 1;
                println!("{:>4} {}: {e}", level.number.unwrap_or(0), level.name);
            }
        }
    }
    println!("{ok} replayed, {bad} failed");
    assert_eq!(bad, 0);
}
