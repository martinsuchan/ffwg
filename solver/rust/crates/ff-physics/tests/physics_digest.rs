//! Port of `Micro/PhysicsDigestTests.cs`: a fingerprint of the physics. For
//! every corpus and micro level, a seeded random walk of thousands of moves -
//! most of them off any solution path, rejected ones and deaths included -
//! hashed into one number, compared to the saved digests.
//!
//! The digests live in `solver/rust/tests-data/physics-digest.csv` once Rust's
//! physics has deliberately changed; until then that file does not exist and
//! the C# suite's `Micro/physics-digest.csv` is read in place (the C# and
//! Rust physics are identical).
//!
//! Hashed per move: the symbol, whether it was accepted, and every field of
//! every model except TouchDir, plus the step count and freshness. TouchDir is
//! excluded deliberately - it is write-only for physics, and the fast path may
//! legitimately leave a stale value there.
//!
//! Rust only (solver/docs/046): `Physics_RejectedMoveChangesNothing` walks a
//! room that does not record touches (`set_record_touches(false)`, as the
//! solvers run) beside one that does: the same but for TouchDir, and a
//! rejected move leaves the first exactly as it was (every field, the grid).
//! After every move its grid must also equal one stamped afresh from the
//! models, which is what `Room::hide` and `Room::step_masked` rely on, and
//! after every fast move `Room::restore_fish_from` must give back the room
//! before it.
//!
//! `UPDATE_BASELINE=1` writes the computed digests to
//! `tests-data/physics-digest.csv` (never to the C# file), which from then on
//! is the one compared: `cargo test --release -p ff-physics --test physics_digest`.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ff_physics::{Dir, Level, Room, RoomSnapshot};
use ff_testkit::{Trial, XorShift, case, fnv1a_utf16, micro_levels, run};

const CLASS: &str = "PhysicsDigestTests";
const STEPS: i32 = 6_000;

fn main() {
    let trials: Vec<Trial> = vec![
        case(format!("{CLASS}::Physics_RandomWalkDigestsUnchanged"), random_walk_digests_unchanged),
        case(format!("{CLASS}::Physics_FastPathMatchesFullRound"), fast_path_matches_full_round),
        case(format!("{CLASS}::Physics_RejectedMoveChangesNothing"), rejected_move_changes_nothing),
    ];
    run(trials);
}

/// Every corpus level (index order) then every micro level, named as in the CSV.
fn levels() -> Vec<(String, Arc<Level>)> {
    let corpus = ff_testkit::corpus();
    let mut levels: Vec<(String, Arc<Level>)> = corpus
        .level_names()
        .unwrap()
        .iter()
        .map(|name| (format!("corpus:{name}"), Arc::new(corpus.load_level(name).unwrap())))
        .collect();
    levels.extend(micro_levels().iter().map(|m| (format!("micro:{}", m.name), Arc::new(m.build()))));
    levels
}

/// C# `Parallel.ForEach`: runs `work` over every entry on all cores.
fn parallel_for_each<T: Sync>(items: &[T], work: impl Fn(&T) + Sync) {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(items.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= items.len() {
                        break;
                    }
                    work(&items[i]);
                }
            });
        }
    });
}

fn random_walk_digests_unchanged() {
    let levels = levels();
    let digests = Mutex::new(BTreeMap::new());
    parallel_for_each(&levels, |(name, level)| {
        let digest = format!("{:016x}", walk(level, name));
        digests.lock().unwrap().insert(name.clone(), digest);
    });
    let digests = digests.into_inner().unwrap();

    // BTreeMap order = ordinal order for these ASCII names, as C# writes them.
    let rust_path = ff_testkit::rust_tests_data_dir().join("physics-digest.csv");
    if ff_testkit::golden::update_baseline() {
        let mut text = String::from("level;steps;digest\n");
        for (name, digest) in &digests {
            text.push_str(&format!("{name};{STEPS};{digest}\n"));
        }

        ff_testkit::golden::write_text(&rust_path, &text);
        println!("UPDATE_BASELINE=1: {} digests written to {}", digests.len(), rust_path.display());
        return;
    }

    let path = if rust_path.is_file() { rust_path } else { ff_testkit::micro_dir().join("physics-digest.csv") };
    let table = ff_testkit::CsvTable::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let saved: HashMap<&str, &str> = table.rows.iter().map(|r| (r[0].as_str(), r[2].as_str())).collect();

    let mut problems = Vec::new();
    for (name, digest) in &digests {
        match saved.get(name.as_str()) {
            None => problems.push(format!("{name}: not in the digest file (new level?)")),
            Some(before) if before != digest => {
                problems.push(format!("{name}: physics changed ({before} -> {digest})"))
            }
            Some(_) => {}
        }
    }

    assert!(
        problems.is_empty(),
        "{} levels behave differently from {}:\n  {}\n(if the physics change is intended, accept it with UPDATE_BASELINE=1)",
        problems.len(),
        path.display(),
        problems.join("\n  ")
    );
    assert_eq!(digests.len(), 100, "82 corpus levels + 18 micro levels");
}

/// The walk: random symbols, branching from a pool of earlier states so it
/// spreads out instead of wandering in one corridor, and starting over from
/// the opening whenever the level is lost or won.
fn walk(level: &Arc<Level>, name: &str) -> u64 {
    let mut room = Room::new(Arc::clone(level)).unwrap();
    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let symbol_count = room.get_move_symbols(&mut symbols) as i32;

    let mut rng = XorShift::new(fnv1a_utf16(name));
    let mut pool: Vec<RoomSnapshot> = vec![room.capture()];
    let mut hash: u64 = 14_695_981_039_346_656_037;
    let mut mix = |value: i64| hash = (hash ^ value as u64).wrapping_mul(1_099_511_628_211);

    for _ in 0..STEPS {
        if rng.next(0, 16) == 0 {
            let i = rng.next(0, pool.len() as i32) as usize;
            room.restore_from(&pool[i]);
        }

        let symbol = symbols[rng.next(0, symbol_count) as usize];
        let ok = room.apply_move(symbol);
        // C# mixes the char as its UTF-16 code unit.
        mix(symbol as i64);
        mix(ok as i64);
        mix(room.step_count() as i64);
        mix(room.is_fresh() as i64);

        for m in &room.models()[..room.model_count()] {
            mix(m.x as i64);
            mix(m.y as i64);
            mix(m.weight as i64
                | ((m.dir as i64) << 8)
                | ((m.out_dir as i64) << 16)
                | (((m.out_capacity as u8) as i64) << 24)
                | ((m.death_rounds_left as i64) << 32));
            mix(m.out_depth as i64);
            mix((m.is_alive as i64)
                | ((m.is_out as i64) << 1)
                | ((m.is_lost as i64) << 2)
                | ((m.is_left as i64) << 3)
                | ((m.busy as i64) << 4)
                | ((m.ready_to_die as i64) << 5)
                | ((m.ready_to_turn as i64) << 6)
                | ((m.ready_to_active as i64) << 7)
                | ((m.pushing as i64) << 8)
                | ((m.last_fall as i64) << 9));
        }

        if !room.is_solvable() || room.is_solved() {
            room.restore_from(&pool[0]);
        } else if ok && rng.next(0, 4) == 0 {
            if pool.len() < 256 {
                pool.push(room.capture());
            } else {
                let i = rng.next(1, pool.len() as i32) as usize;
                room.capture_to(&mut pool[i]);
            }
        }
    }

    hash
}

/// The fast path (room/fast_path.rs, review P2) against the full round, move
/// for move: two rooms walked in lockstep, one with the shortcut and one
/// without, compared field by field after every move. Stronger than the digest
/// for this purpose - it names the first move that differs.
///
/// C# seeds from `name.GetHashCode()` (randomised per process); this uses the
/// name's FNV-1a hash with the same `^ 0x5DEECE66D`, so runs are repeatable.
fn fast_path_matches_full_round() {
    let levels = levels();
    let problems = Mutex::new(Vec::new());
    parallel_for_each(&levels, |(name, level)| {
        if let Some(problem) = lockstep(level, name) {
            problems.lock().unwrap().push(problem);
        }
    });

    let problems = problems.into_inner().unwrap();
    assert!(
        problems.is_empty(),
        "{} levels where the fast path differs:\n  {}",
        problems.len(),
        problems.iter().take(10).cloned().collect::<Vec<_>>().join("\n  ")
    );
}

fn lockstep(level: &Arc<Level>, name: &str) -> Option<String> {
    let mut fast = Room::new(Arc::clone(level)).unwrap();
    fast.set_use_fast_path(true);
    let mut full = Room::new(Arc::clone(level)).unwrap();
    full.set_use_fast_path(false);
    let mut symbols = vec!['\0'; fast.move_symbol_count()];
    let symbol_count = fast.get_move_symbols(&mut symbols) as i32;

    let mut rng = XorShift::new(fnv1a_utf16(name) ^ 0x5_DEEC_E66D);
    let mut pool: Vec<RoomSnapshot> = vec![fast.capture()];

    for step in 0..STEPS {
        if rng.next(0, 16) == 0 {
            let from = &pool[rng.next(0, pool.len() as i32) as usize];
            fast.restore_from(from);
            full.restore_from(from);
        }

        let symbol = symbols[rng.next(0, symbol_count) as usize];
        let ok_fast = fast.apply_move(symbol);
        let ok_full = full.apply_move(symbol);
        let difference = difference(&fast, &full);
        if ok_fast != ok_full || difference.is_some() {
            let what = if ok_fast != ok_full {
                format!("accepted {ok_fast} vs {ok_full}")
            } else {
                difference.unwrap_or_default()
            };
            return Some(format!("{name}, step {step}, '{symbol}': {what}"));
        }

        if !fast.is_solvable() || fast.is_solved() {
            fast.restore_from(&pool[0]);
            full.restore_from(&pool[0]);
        } else if ok_fast && rng.next(0, 4) == 0 && pool.len() < 256 {
            pool.push(fast.capture());
        }
    }

    None
}

/// A room with `set_record_touches(false)` against the default one, move for
/// move: the same everywhere but TouchDir, and after a rejected move exactly
/// as before it - every field of every model, the step count, the grid.
fn rejected_move_changes_nothing() {
    let levels = levels();
    let problems = Mutex::new(Vec::new());
    parallel_for_each(&levels, |(name, level)| {
        if let Some(problem) = untouched(level, name) {
            problems.lock().unwrap().push(problem);
        }
    });

    let problems = problems.into_inner().unwrap();
    assert!(
        problems.is_empty(),
        "{} levels where a rejected move or the touch switch changes something:
  {}",
        problems.len(),
        problems.iter().take(10).cloned().collect::<Vec<_>>().join(
            "
  "
        )
    );
}

fn untouched(level: &Arc<Level>, name: &str) -> Option<String> {
    let mut plain = Room::new(Arc::clone(level)).unwrap();
    let mut quiet = Room::new(Arc::clone(level)).unwrap();
    quiet.set_record_touches(false);
    let mut symbols = vec!['\0'; plain.move_symbol_count()];
    let symbol_count = plain.get_move_symbols(&mut symbols) as i32;
    let grid = |room: &Room| -> Vec<i32> {
        let level = room.level();
        (0..level.height)
            .flat_map(|y| (0..level.width).map(move |x| (x, y)))
            .map(|(x, y)| room.get_model(x, y))
            .collect()
    };

    let mut rng = XorShift::new(fnv1a_utf16(name) ^ 0x7A11);
    let mut pool: Vec<RoomSnapshot> = vec![plain.capture()];
    let mut stamped = Room::new(Arc::clone(level)).unwrap();
    let mobile: Vec<usize> = level.mutable_models.to_vec();
    let mut saved = vec![ff_physics::ModelState::default(); mobile.len()];
    let mut fast = 0;
    let mut rejected = 0;
    for step in 0..STEPS {
        if rng.next(0, 16) == 0 {
            let from = &pool[rng.next(0, pool.len() as i32) as usize];
            plain.restore_from(from);
            quiet.restore_from(from);
        }

        let (models, steps, cells) = (quiet.models().to_vec(), quiet.step_count(), grid(&quiet));
        quiet.save_mobile(&mut saved, &mobile);
        let symbol = symbols[rng.next(0, symbol_count) as usize];
        let ok_plain = plain.apply_move(symbol);
        let ok_quiet = quiet.apply_move(symbol);
        if ok_plain != ok_quiet {
            return Some(format!("{name}, step {step}, '{symbol}': accepted {ok_plain} vs {ok_quiet}"));
        }
        if let Some(what) = difference(&plain, &quiet) {
            return Some(format!("{name}, step {step}, '{symbol}': {what}"));
        }
        stamped.restore_from(&quiet.capture());
        if grid(&stamped) != grid(&quiet) {
            return Some(format!("{name}, step {step}, '{symbol}': the grid differs from one stamped from the models"));
        }
        if quiet.last_move_was_fast() {
            fast += 1;
            let fish = level.units.iter().find(|u| u.symbols().contains(&symbol)).unwrap().model;
            let n = mobile.iter().position(|&m| m == fish).unwrap();
            stamped.restore_fish_from(&saved, &mobile, n);
            if stamped.models() != &models[..] || grid(&stamped) != cells {
                return Some(format!("{name}, step {step}, '{symbol}': restore_fish_from did not undo the fast move"));
            }
        }
        if !ok_quiet {
            rejected += 1;
            if quiet.models() != &models[..]
                || quiet.step_count() != steps
                || grid(&quiet) != cells
                || !quiet.is_fresh()
            {
                return Some(format!("{name}, step {step}, '{symbol}': the rejected move changed the room"));
            }
        }

        if !plain.is_solvable() || plain.is_solved() {
            plain.restore_from(&pool[0]);
            quiet.restore_from(&pool[0]);
        } else if ok_plain && rng.next(0, 4) == 0 && pool.len() < 256 {
            pool.push(plain.capture());
        }
    }

    (rejected == 0 || fast == 0).then(|| format!("{name}: {rejected} rejected and {fast} fast moves in {STEPS} steps"))
}

/// First field (other than TouchDir) where the two rooms differ, or `None`.
fn difference(a: &Room, b: &Room) -> Option<String> {
    if a.step_count() != b.step_count() || a.is_fresh() != b.is_fresh() {
        return Some(format!(
            "step count {}/{}, fresh {}/{}",
            a.step_count(),
            b.step_count(),
            a.is_fresh(),
            b.is_fresh()
        ));
    }

    for i in 0..a.model_count() {
        let (mut x, mut y) = (*a.state(i), *b.state(i));
        x.touch_dir = Dir::No;
        y.touch_dir = Dir::No;
        if x != y {
            return Some(format!(
                "model {i} ({}): fast ({},{}) alive={} left={} out={}, full ({},{}) alive={} left={} out={}",
                a.level().models[i].kind,
                x.x,
                x.y,
                x.is_alive,
                x.is_left,
                x.is_out,
                y.x,
                y.y,
                y.is_alive,
                y.is_left,
                y.is_out
            ));
        }
    }

    for y in 0..a.level().height {
        for x in 0..a.level().width {
            if a.get_model(x, y) != b.get_model(x, y) {
                return Some(format!("grid cell ({x},{y}): {} vs {}", a.get_model(x, y), b.get_model(x, y)));
            }
        }
    }

    None
}
