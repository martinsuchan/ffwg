//! `ffsolve smooth <level> | --all` (Program.cs `Smooth`): reorders a
//! solution's moves without making it longer (solver/docs/031): the game's
//! original moves where they fit between shared states, elsewhere fewer fish
//! switches. `--write` puts the result in legacy/solution (and in
//! solver/solutions where that holds the level), in the same file format as C#.

use std::path::Path;
use std::sync::Arc;

use ff_physics::Corpus;
use ff_search::solution_smoother::SolutionSmoother;

use crate::cli::{
    CommandResult, has_flag, pad_left, pad_right, read_all_text, read_saved_moves, solution_file_text, take_option,
};
use crate::format::custom;
use crate::{errln, outln};

pub(crate) fn smooth(corpus: &Corpus, args: &[String]) -> CommandResult {
    let all = has_flag(args, "--all");
    let write = has_flag(args, "--write");
    let no_reference = has_flag(args, "--no-reference");
    let moves = take_option(args, "--moves");
    let from = take_option(args, "--from");
    let reference_file = take_option(args, "--reference");
    let out_path = take_option(args, "--out");
    if !all && args.len() < 2 {
        errln!("smooth needs a level name, or --all");
        return Ok(2);
    }

    if all && (moves.is_some() || from.is_some() || reference_file.is_some() || out_path.is_some()) {
        errln!("smooth --all takes no --moves/--from/--reference/--out");
        return Ok(2);
    }

    // --all: the levels whose original moved to legacy/solution/old.
    let old_dir = corpus.solutions_dir().join(Corpus::ORIGINAL_SOLUTIONS_FOLDER);
    let levels: Vec<String> = if all {
        corpus.level_names()?.iter().filter(|l| old_dir.join(format!("{l}.lua")).is_file()).cloned().collect()
    } else {
        vec![args[1].clone()]
    };
    let own_dir = corpus.levels_dir().parent().unwrap_or(Path::new(".")).join("solutions");

    outln!(
        "{} {} {} {} {} {} {}",
        pad_right("level", 12),
        pad_left("moves", 11),
        pad_left("switches", 11),
        pad_left("from orig.", 13),
        pad_left("shared states", 15),
        pad_left("changes", 8),
        pad_left("s", 6)
    );
    let mut failures = 0;
    for level in &levels {
        if !corpus.has_level(level) {
            outln!("{} no exported level", pad_right(level, 12));
            failures += 1;
            continue;
        }

        let mut input = moves.map(str::to_string);
        if input.is_none()
            && let Some(from) = from
        {
            input = Some(read_saved_moves(&read_all_text(from)?).ok_or_else(|| format!("{from}: no saved_moves"))?);
        }

        let Some(input) = input.or_else(|| corpus.try_read_solution(level)) else {
            outln!("{} no solution", pad_right(level, 12));
            failures += 1;
            continue;
        };

        let reference = if let Some(file) = reference_file {
            Some(read_saved_moves(&read_all_text(file)?).ok_or_else(|| format!("{file}: no saved_moves"))?)
        } else if !no_reference {
            corpus.try_read_original_solution(level)
        } else {
            None
        };

        let r = SolutionSmoother::new(&Arc::new(corpus.load_level(level)?))?.smooth(&input, reference.as_deref())?;
        let length = r.moves.encode_utf16().count();
        let pct = |x: usize| {
            if length == 0 { "-".to_string() } else { custom(100.0 * x as f64 / length as f64, 0, 0) + "%" }
        };
        outln!(
            "{} {}->{} {} -> {} {} -> {} {} -> {} {} {}",
            pad_right(level, 12),
            pad_left(&r.input_length.to_string(), 5),
            pad_right(&length.to_string(), 5),
            pad_left(&r.switches_before.to_string(), 4),
            pad_right(&r.switches_after.to_string(), 4),
            pad_left(&pct(r.reference_moves_before), 5),
            pad_right(&pct(r.reference_moves_after), 5),
            pad_left(&r.shared_states_before.to_string(), 6),
            pad_right(&r.shared_states_after.to_string(), 6),
            pad_left(&r.accepted.to_string(), 8),
            pad_left(&custom(r.seconds, 1, 1), 6)
        );

        if let Some(path) = out_path {
            std::fs::write(path, solution_file_text(&r.moves))?;
            outln!("  written to {path}");
        }

        if write && r.changed {
            for dir in [corpus.solutions_dir(), own_dir.as_path()] {
                let path = dir.join(format!("{level}.lua"));
                if dir == corpus.solutions_dir() || path.is_file() {
                    std::fs::write(&path, solution_file_text(&r.moves))?;
                }
            }

            outln!(
                "  written to legacy/solution{}",
                if own_dir.join(format!("{level}.lua")).is_file() { " and solver/solutions" } else { "" }
            );
        }

        if length < r.input_length {
            outln!("  {level}: {} move(s) shorter - record it in ff1-results.csv", r.input_length - length);
        }
    }

    Ok(if failures == 0 { 0 } else { 1 })
}
