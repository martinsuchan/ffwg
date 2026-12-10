//! `ffsolve verify <level> | --all | <level> --moves S` (Program.cs `Verify`):
//! replays the recorded solution (or `--moves`) and reports Solved per level.

use std::sync::Arc;
use std::time::Instant;

use ff_physics::{Corpus, Room, SolutionValidator};

use crate::cli::{CommandResult, has_flag, pad_left, pad_right, take_option};
use crate::format;
use crate::{errln, outln};

pub(crate) fn verify(corpus: &Corpus, args: &[String]) -> CommandResult {
    let moves = take_option(args, "--moves");
    let all = has_flag(args, "--all");
    if !all && args.len() < 2 {
        errln!("verify needs a level name, or --all");
        return Ok(2);
    }

    let levels: Vec<String> = if all { corpus.level_names()?.to_vec() } else { vec![args[1].clone()] };

    let (mut solved, mut failed, mut missing) = (0, 0, 0);
    let mut total_moves: i64 = 0;
    let started = Instant::now();

    for level in &levels {
        if !corpus.has_level(level) {
            outln!("{} {} no exported level ({level}.json)", pad_right("SKIP", 7), pad_right(level, 14));
            missing += 1;
            continue;
        }

        let solution = match moves {
            Some(m) => m.to_string(),
            None => match corpus.try_read_solution(level) {
                Some(s) => s,
                None => {
                    outln!("{} {} no reference solution", pad_right("SKIP", 7), pad_right(level, 14));
                    missing += 1;
                    continue;
                }
            },
        };

        let mut room = Room::new(Arc::new(corpus.load_level(level)?))?;
        let result = SolutionValidator::validate(&mut room, &solution);
        total_moves += result.steps as i64;

        let steps = pad_left(&result.steps.to_string(), 5);
        if result.solved {
            solved += 1;
            outln!("{} {} {steps} moves", pad_right("SOLVED", 7), pad_right(level, 14));
        } else {
            failed += 1;
            let why = result.error.as_deref().unwrap_or("played out but the room is not solved");
            outln!("{} {} {steps} moves - {why}", pad_right("FAILED", 7), pad_right(level, 14));
        }
    }

    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    outln!();
    outln!(
        "{solved}/{} solved{} - {total_moves} moves in {} ms",
        solved + failed,
        if missing > 0 { format!(", {missing} skipped") } else { String::new() },
        format::fixed(elapsed_ms, 0)
    );
    Ok(if failed == 0 { 0 } else { 1 })
}
