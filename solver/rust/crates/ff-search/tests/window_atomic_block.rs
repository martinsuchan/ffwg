//! Port of `WindowAtomicBlockTests.cs`: `WindowOptions::block`, windoze's bonus
//! part (the extra couple's moves) played as one move, so a window may span the
//! hand-over and move it. The block starts only where the big fish's blocked
//! push touches the bonus window, as code.lua demands (solver/docs/035).

use std::sync::Arc;

use ff_physics::{Level, Room, SolutionValidator};
use ff_search::level_reduction::LevelReduction;
use ff_search::window_optimizer::{AtomicBlock, WindowOptimizer, WindowOptions};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "WindowAtomicBlockTests";
const BIG: usize = 11;
const FRAME: usize = 4;
const HAND_OVER: usize = 163;
const BLOCK_LENGTH: usize = 164;

fn windoze() -> (Arc<Level>, String, AtomicBlock) {
    let level = Arc::new(ff_testkit::corpus().load_level("windoze").unwrap());
    let moves = ff_testkit::corpus().try_read_solution("windoze").expect("windoze solution");
    let block = AtomicBlock::new(&moves[HAND_OVER..HAND_OVER + BLOCK_LENGTH], '#', BIG, FRAME);
    (level, moves, block)
}

fn solves(level: &Arc<Level>, moves: &str) -> bool {
    SolutionValidator::validate(&mut Room::new(level.clone()).unwrap(), moves).solved
}

fn main() {
    let trials: Vec<Trial> = vec![
        case(format!("{CLASS}::Compress_AndExpand_RoundTrip"), round_trip),
        case(format!("{CLASS}::AWindowAcrossTheHandOver_RemovesADetourAroundIt"), across_the_hand_over),
        case(format!("{CLASS}::TheBlock_StartsOnlyAtTheTouch"), starts_only_at_the_touch),
        case(format!("{CLASS}::TheBound_NeverExceedsTheMovesAcrossTheBlock"), bound_across_the_block),
    ];
    run(trials);
}

fn round_trip() {
    let (_, moves, block) = windoze();
    let compressed = block.compress(&moves).unwrap();
    assert_eq!(moves.len() - BLOCK_LENGTH + 1, compressed.len());
    assert_eq!(b'#', compressed.as_bytes()[HAND_OVER]);
    assert_eq!(moves, block.expand(&compressed));
}

/// A detour wrapped around the hand-over (one normal-fish move before it,
/// another after it, that the original does without), chosen so that windows
/// on either side alone (`symbols`) cannot take it out: a window that spans the
/// block must, and the optimiser gets back to the original length.
fn across_the_hand_over() {
    let (level, moves, block) = windoze();
    let options = WindowOptions {
        window: 6,
        stride: 1,
        node_limit: 200_000,
        threads: 2,
        symbols: Some("udlrUDLR".into()),
        ..WindowOptions::default()
    };

    let symbols = options.symbols.clone().unwrap();
    let mut detoured: Option<String> = None;
    for there in symbols.chars() {
        for back in symbols.chars() {
            let candidate =
                format!("{}{there}{}{back}{}", &moves[..HAND_OVER], block.moves, &moves[HAND_OVER + BLOCK_LENGTH..]);
            if detoured.is_none()
                && solves(&level, &candidate)
                && WindowOptimizer::new(level.clone(), None).optimize(&candidate, &options).unwrap().moves.len()
                    == candidate.len()
            {
                detoured = Some(candidate);
            }
        }
    }

    let detoured = detoured.expect("no detour around the hand-over that only a window across it removes");
    let atomic = WindowOptimizer::new(level.clone(), None)
        .optimize(&detoured, &WindowOptions { block: Some(block.clone()), ..options })
        .unwrap();
    assert_eq!(moves.len(), atomic.moves.len()); // (when written: the small fish's l before it, r after)
    assert!(atomic.moves.contains(&block.moves));
    assert!(solves(&level, &atomic.moves));
}

/// The block needs the big fish's touch: one step of it off the window and it does not start.
fn starts_only_at_the_touch() {
    let (level, moves, block) = windoze();
    let mut room = Room::new(level.clone()).unwrap();
    for m in moves[..HAND_OVER].chars() {
        assert!(room.apply_move(m));
    }

    let hand_over = room.capture();
    let big = *level.units.iter().find(|u| u.model == BIG).unwrap();
    assert!(block.try_play(&mut room, &big, &mut |r: &mut Room| r.restore_from(&hand_over)));

    // Moved away from the window (the move before the hand-over, undone).
    room.restore_from(&hand_over);
    let last = moves.as_bytes()[HAND_OVER - 1] as char;
    let away = if last == big.up {
        big.down
    } else if last == big.down {
        big.up
    } else if last == big.left {
        big.right
    } else {
        big.left
    };
    assert!(room.apply_move(away));
    let off = room.capture();
    assert!(!block.try_play(&mut room, &big, &mut |r: &mut Room| r.restore_from(&off)));
}

/// Admissible across the block: from any room before the hand-over to one after
/// it, the bound never exceeds the moves the solution takes there, the block
/// counted as one.
fn bound_across_the_block() {
    let (level, moves, block) = windoze();
    let mut room = Room::new(level.clone()).unwrap();
    let mut states = vec![room.capture()];
    for m in moves.chars() {
        assert!(room.apply_move(m));
        states.push(room.capture());
    }

    let optimizer = WindowOptimizer::new(level.clone(), Some(LevelReduction::verified(&level, Some(&moves)).unwrap()));
    let mut estimate =
        optimizer.estimator(Some(&WindowOptions { block: Some(block), ..WindowOptions::default() })).unwrap();
    let after = HAND_OVER + BLOCK_LENGTH;
    for k in (0..=HAND_OVER).step_by(3) {
        for j in (after..states.len()).step_by(7) {
            let taken = (HAND_OVER - k) + 1 + (j - after);
            let h = estimate(&states[k], &states[j]);
            assert!(
                h <= taken as i32,
                "from step {k} to {j} the bound says {h}, the solution takes {taken} (block = 1)"
            );
        }
    }
}
