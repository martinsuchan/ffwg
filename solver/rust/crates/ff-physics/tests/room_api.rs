//! Wave 1b smoke checks of the Room's search-facing API that the digest test
//! does not reach: state keys (write / restore_from_key / restore_mobile) and
//! the save_mobile / restore_mobile_from undo, over random walks on every
//! corpus level. Not a C# test file (the C# StateLayerTests are ported
//! separately); these only pin the round trips the search relies on.

use std::sync::Arc;

use ff_physics::{Level, ModelState, Room};
use ff_testkit::{Trial, XorShift, case, fnv1a_utf16, run};

fn main() {
    let corpus = ff_testkit::corpus();
    let mut trials: Vec<Trial> = Vec::new();
    for name in corpus.level_names().unwrap() {
        let name = name.clone();
        trials.push(case(format!("RoomApiSmoke::state_round_trips::{name}"), move || {
            let level = Arc::new(ff_testkit::corpus().load_level(&name).unwrap());
            round_trips(&level, &name);
        }));
    }

    trials.push(case("RoomApiSmoke::room_is_send_and_sync", || {
        fn check<T: Send + Sync + 'static>() {}
        check::<Room>();
        check::<ff_physics::RoomSnapshot>();
    }));

    run(trials);
}

fn grid(room: &Room) -> Vec<i32> {
    let level = room.level();
    (0..level.height).flat_map(|y| (0..level.width).map(move |x| (x, y))).map(|(x, y)| room.get_model(x, y)).collect()
}

fn key(room: &Room) -> Vec<u8> {
    let mut key = vec![0u8; room.state_key_size()];
    room.write_state_key(&mut key);
    key
}

fn round_trips(level: &Arc<Level>, name: &str) {
    let mut room = Room::new(Arc::clone(level)).unwrap();
    let mut keyed = Room::new(Arc::clone(level)).unwrap();
    let mut mobile = Room::new(Arc::clone(level)).unwrap();
    let models: Vec<usize> = level.mutable_models.to_vec();
    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let count = room.get_move_symbols(&mut symbols) as i32;
    let mut rng = XorShift::new(fnv1a_utf16(name));
    let start = room.capture();
    let mut saved = vec![ModelState::default(); models.len()];

    for step in 0..1500 {
        let before_key = key(&room);
        let before_grid = grid(&room);
        room.save_mobile(&mut saved, &models);

        let symbol = symbols[rng.next(0, count) as usize];
        let ok = room.apply_move(symbol);
        if !room.is_solvable() || room.is_solved() {
            room.restore_from(&start);
            continue;
        }

        // A settled, solvable state is its key: rebuild it from scratch, and
        // incrementally from wherever the other room happens to be.
        let k = key(&room);
        keyed.restore_from_key(&k);
        assert_eq!(key(&keyed), k, "{name} step {step}: restore_from_key");
        assert_eq!(grid(&keyed), grid(&room), "{name} step {step}: restore_from_key grid");
        mobile.restore_mobile(&k, &models);
        assert_eq!(key(&mobile), k, "{name} step {step}: restore_mobile");
        assert_eq!(grid(&mobile), grid(&room), "{name} step {step}: restore_mobile grid");

        // Undo by snapshot copy, then redo the same move: same result.
        if ok && rng.next(0, 3) == 0 {
            let after: Vec<ModelState> = room.models().to_vec();
            room.restore_mobile_from(&saved, &models);
            assert_eq!(key(&room), before_key, "{name} step {step}: restore_mobile_from key");
            assert_eq!(grid(&room), before_grid, "{name} step {step}: restore_mobile_from grid");
            assert!(room.apply_move(symbol));
            assert_eq!(room.models(), &after[..], "{name} step {step}: redo");
        }
    }
}
