//! Every stored solution has to solve its room with the stars its file claims, and no file may
//! claim a bound above its own solution.

use ff2solve::keys;
use ff2solve::level::{Dir, Species, load_all, snail_forward};
use ff2solve::reference::{Outcome, Room};
use ff2solve::solution;
use ff2solve::store;

#[test]
fn stored_solutions_work() {
    let mut count = 0;
    for level in load_all() {
        let r = store::read(&store::folder(), &level).unwrap();
        if r.moves.is_empty() {
            continue;
        }
        let v =
            solution::verify(&level, &r.moves).unwrap_or_else(|e| panic!("{}: {e}", level.name));
        assert_eq!(
            (v.moves, v.stars),
            (r.moves.len(), r.stars),
            "{}",
            level.name
        );
        assert!(
            r.stars < level.stars() || r.at_least as usize <= r.moves.len(),
            "{}: bound above the solution",
            level.name
        );
        let again = solution::parse(&solution::format(&r.moves)).unwrap();
        assert_eq!(again, r.moves, "{}", level.name);
        count += 1;
    }
    println!("{count} solutions");
}

/// The game stores only the moves it counts, and its playback and the hall of fame go by them. A
/// solution that needs anything else in between has its own folder.
#[test]
fn only_uncounted_solutions_need_more_than_their_moves() {
    for level in load_all() {
        let best = store::read(&store::folder(), &level).unwrap();
        if !best.moves.is_empty() {
            let (_, free) = solution::replay(&level, &best.moves).unwrap();
            assert!(free.iter().all(Vec::is_empty), "{}: {free:?}", level.name);
        }
        let r = store::read(&store::folder().join("uncounted"), &level).unwrap();
        if r.moves.is_empty() {
            continue;
        }
        assert!(
            solution::verify(&level, &r.moves).is_err(),
            "{}",
            level.name
        );
        let v = solution::verify_uncounted(&level, &r.moves).unwrap();
        assert_eq!((v.moves, v.stars), (r.moves.len(), r.stars));
        assert!(v.moves < best.moves.len(), "{}: no use", level.name);
    }
}

/// The files to play from, read back and pressed key by key: a press does what the game does with
/// it, seen from the critter as it stands then.
#[test]
fn solutions_can_be_played_by_keys() {
    let folders = [store::folder(), store::folder().join("uncounted")];
    let all = load_all();
    for (folder, level) in folders.iter().flat_map(|f| all.iter().map(move |l| (f, l))) {
        let r = store::read(folder, level).unwrap();
        if !r.complete(level) {
            continue;
        }
        let text = keys::text(level, &r.moves).unwrap();
        let mut room = Room::new(level);
        let mut counted = 0;
        let mut end = Outcome::Rest;
        let presses = text.split_once("\n\n").unwrap().1.lines().flat_map(|line| {
            let (name, arrows) = line.split_at(line.find(|c: char| !c.is_ascii()).unwrap());
            let critter = (0..level.critters.len())
                .find(|&k| keys::critter_key(level, k).unwrap().1 == name.trim())
                .unwrap();
            arrows
                .chars()
                .filter(|c| *c != ' ')
                .map(move |c| (critter, c))
        });
        for (critter, c) in presses {
            assert_eq!(end, Outcome::Rest, "{}: keys after the end", level.name);
            let (dir, thin) = match c {
                '🠈' => (Dir::Left, false),
                '🠊' => (Dir::Right, false),
                '🠉' => (Dir::Up, false),
                '🠋' => (Dir::Down, false),
                '←' => (Dir::Left, true),
                '→' => (Dir::Right, true),
                '↑' => (Dir::Up, true),
                '↓' => (Dir::Down, true),
                _ => panic!("{}: {c:?}", level.name),
            };
            let body = &room.body[level.critters[critter]];
            let species = level.objects[level.critters[critter]].critter.unwrap();
            // The way this key turns the critter, if it does.
            let (turns, sense) = if species == Species::Snail {
                let back = dir == snail_forward(body.look, body.stick).opposite();
                (
                    back,
                    if back {
                        body.look.opposite()
                    } else {
                        body.look
                    },
                )
            } else {
                (species.is_fish() && dir == body.look.opposite(), dir)
            };
            if thin && species.is_crab() {
                // A try in vain, which the game does not count.
                let tried = room.step(critter, dir);
                assert_eq!(tried, Outcome::Blocked, "{}", level.name);
                end = room.outcome();
                continue;
            }
            assert_eq!(turns, thin, "{}: a turn or not", level.name);
            if thin {
                room.turn(critter);
                end = room.outcome();
                continue;
            }
            end = room.step(critter, sense);
            counted += 1;
        }
        assert_eq!(
            (end, counted),
            (Outcome::Solved, r.moves.len()),
            "{}",
            level.name
        );
    }
}
