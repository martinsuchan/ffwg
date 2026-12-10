//! `ffsolve info <level>` (Program.cs `Info`): size, models, goals, branching
//! factor, and the settled start's flags.

use std::fmt::Write as _;
use std::sync::Arc;

use ff_physics::{Corpus, GoalKind, Level, Room, Weight};

use crate::cli::CommandResult;
use crate::format::cs_bool;
use crate::{errln, outln};

pub(crate) fn info(corpus: &Corpus, args: &[String]) -> CommandResult {
    if args.len() < 2 {
        errln!("info needs a level name");
        return Ok(2);
    }

    let level = Arc::new(corpus.load_level(&args[1])?);
    let room = Room::new(Arc::clone(&level))?;
    for line in info_text(&level, &room).lines() {
        outln!("{line}");
    }

    Ok(0)
}

/// The full `info` output, one line per C# Console.WriteLine (each ended by a
/// plain line feed here; the command prints them with [`crate::outln`]).
pub(crate) fn info_text(level: &Level, room: &Room) -> String {
    let (mut light, mut heavy, mut fixed, mut fish) = (0, 0, 0, 0);
    for def in &level.models[..level.model_count()] {
        match def.weight {
            Weight::Fixed => fixed += 1,
            Weight::Heavy => heavy += 1,
            _ => light += 1,
        }

        if def.is_alive {
            fish += 1;
        }
    }

    let mut out = String::new();
    writeln!(out, "level      {}", level.name).unwrap();
    writeln!(out, "room       {} x {} cells", level.width, level.height).unwrap();
    writeln!(out, "models     {} ({fish} fish, {light} light, {heavy} heavy, {fixed} fixed)", level.model_count())
        .unwrap();

    let mut symbols = vec!['\0'; room.move_symbol_count()];
    let count = room.get_move_symbols(&mut symbols);
    let text: String = symbols[..count].iter().collect();
    writeln!(out, "symbols    {text}  (branching factor {count})").unwrap();

    out.push_str("goals      ");
    for (i, def) in level.models[..level.model_count()].iter().enumerate() {
        if def.goal != GoalKind::No {
            write!(out, "[{i}] {}={}  ", def.kind, def.goal.name()).unwrap();
        }
    }

    out.push('\n');
    writeln!(
        out,
        "settled    fresh={} solvable={} solved={}",
        cs_bool(room.is_fresh()),
        cs_bool(room.is_solvable()),
        cs_bool(room.is_solved())
    )
    .unwrap();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus() -> Corpus {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        Corpus::resolve_from(None, None, &[manifest]).unwrap()
    }

    fn text(corpus: &Corpus, name: &str) -> String {
        let level = Arc::new(corpus.load_level(name).unwrap());
        let room = Room::new(Arc::clone(&level)).unwrap();
        info_text(&level, &room)
    }

    /// Spot check against C# `ffsolve info start` (2026-12-10).
    #[test]
    fn start_matches_csharp() {
        assert_eq!(
            text(&corpus(), "start"),
            "level      start\nroom       29 x 27 cells\nmodels     8 (2 fish, 6 light, 1 heavy, 1 fixed)\n\
             symbols    udlrUDLR  (branching factor 8)\ngoals      [5] fish_small=Escape  [6] fish_big=Escape  \n\
             settled    fresh=True solvable=True solved=False\n"
        );
    }

    /// The full comparison: FF_INFO_CS names a file holding C# `ffsolve info`
    /// for every level file (any order, CRLF or LF). Skipped when unset.
    #[test]
    fn every_level_matches_csharp_dump() {
        let Ok(path) = std::env::var("FF_INFO_CS") else {
            return;
        };

        let dump = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let mut expected: Vec<String> = dump.split("level      ").skip(1).map(|b| format!("level      {b}")).collect();
        expected.sort();
        let corpus = corpus();
        let mut actual: Vec<String> = std::fs::read_dir(corpus.levels_dir())
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
            .filter(|n| n != "index" && n != "images")
            .map(|n| text(&corpus, &n))
            .collect();
        actual.sort();
        assert_eq!(actual, expected);
    }
}
