//! `ffsolve trace <level>` (Program.cs `Trace`): ground truth for the
//! transformer/ tree (solver/docs/037), the state of every model after every
//! move, as JSON lines. Read by `transformer/fft` and
//! `solver/report/render-levels.py`, so the output is byte-identical to C#'s
//! (CRLF line ends on Windows, as `TextWriter.WriteLine`):
//!
//! ```text
//! {"level":..,"width":..,"height":..,"models":[{"kind","x","y"},..]}   header
//! {"walk":w,"i":k,"move":"r","ok":true,"s":[[x,y,left,alive,out,lost,deathRounds],..]}
//! {"distances":model,"w":..,"h":..,"d":[..]}   with --distances, index (y*w+x)*2+facing
//! ```
//!
//! Step i=0 of each walk is the settled start (move ""). A rejected move leaves
//! the room unchanged and is still recorded, with "ok":false. Random walks draw
//! from [`DotNetRandom`], .NET's seeded `System.Random`.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::Arc;

use ff_physics::{Corpus, Room};
use ff_search::relaxed_distance::RelaxedDistance;

use crate::cli::{CommandResult, NEWLINE, has_flag, parse_int_strict, read_all_text, read_saved_moves, take_option};
use crate::dotnet_random::DotNetRandom;
use crate::errln;

pub(crate) fn trace(corpus: &Corpus, args: &[String]) -> CommandResult {
    let moves = take_option(args, "--moves");
    let from = take_option(args, "--from");
    let out_path = take_option(args, "--out");
    let walks = parse_int_strict(take_option(args, "--walks").unwrap_or("0"))?;
    let length = parse_int_strict(take_option(args, "--length").unwrap_or("200"))?;
    let seed = parse_int_strict(take_option(args, "--seed").unwrap_or("1"))?;
    let distances = has_flag(args, "--distances");
    if args.len() < 2 || args[1].starts_with("--") {
        errln!("trace needs a level name");
        return Ok(2);
    }

    let name = &args[1];
    let level = Arc::new(corpus.load_level(name)?);
    let mut room = Room::new(Arc::clone(&level))?;

    let mut writer: Box<dyn Write> = match out_path {
        None => Box::new(BufWriter::new(std::io::stdout().lock())),
        Some(path) => Box::new(BufWriter::new(File::create(path)?)),
    };

    let mut line = String::new();
    write!(line, "{{\"level\":\"{name}\",\"width\":{},\"height\":{},\"models\":[", level.width, level.height)?;
    for i in 0..level.model_count() {
        let def = &level.models[i];
        write!(line, "{}{{\"kind\":\"{}\",\"x\":{},\"y\":{}}}", if i > 0 { "," } else { "" }, def.kind, def.x, def.y)?;
    }

    line.push_str("]}");
    write_line(&mut writer, &line)?;

    let write_step = |writer: &mut Box<dyn Write>, room: &Room, walk: i32, step: i32, mv: &str, ok: bool| {
        let mut line = String::new();
        write!(line, "{{\"walk\":{walk},\"i\":{step},\"move\":\"{mv}\",\"ok\":{ok},\"s\":[").unwrap();
        for i in 0..room.model_count() {
            let m = room.state(i);
            write!(
                line,
                "{}[{},{},{},{},{},{},{}]",
                if i > 0 { "," } else { "" },
                m.x,
                m.y,
                u8::from(m.is_left),
                u8::from(m.is_alive),
                u8::from(m.is_out),
                u8::from(m.is_lost),
                m.death_rounds_left
            )
            .unwrap();
        }

        line.push_str("]}");
        write_line(writer, &line)
    };

    if walks > 0 {
        let mut rng = DotNetRandom::new(seed);
        let mut symbols = vec!['\0'; room.move_symbol_count()];
        let symbol_count = room.get_move_symbols(&mut symbols);
        for w in 0..walks {
            room.reset();
            write_step(&mut writer, &room, w, 0, "", true)?;
            for k in 1..=length {
                let c = symbols[rng.next_max(symbol_count as i32) as usize];
                let ok = room.apply_move(c);
                write_step(&mut writer, &room, w, k, c.encode_utf8(&mut [0; 4]), ok)?;
                if room.is_solved() {
                    break;
                }
            }
        }
    } else {
        let mut input = moves.map(str::to_string);
        if input.is_none()
            && let Some(from) = from
        {
            let text = read_all_text(from)?;
            input = Some(read_saved_moves(&text).ok_or_else(|| format!("{from}: no saved_moves"))?);
        }

        let input = match input.or_else(|| corpus.try_read_solution(name)) {
            Some(input) => input,
            None => {
                writer.flush()?;
                errln!("{name}: no solution - pass --moves or --from");
                return Ok(2);
            }
        };

        room.reset();
        write_step(&mut writer, &room, 0, 0, "", true)?;
        for (k, c) in input.chars().enumerate() {
            let ok = room.apply_move(c);
            write_step(&mut writer, &room, 0, k as i32 + 1, c.encode_utf8(&mut [0; 4]), ok)?;
        }
    }

    if distances {
        let walls = RelaxedDistance::build_wall_grid(&level);
        for unit in level.units.iter() {
            let field = RelaxedDistance::to_exit(&level, unit.model, &walls, false, None);
            let mut line = String::new();
            write!(line, "{{\"distances\":{},\"w\":{},\"h\":{},\"d\":[", unit.model, level.width, level.height)?;
            for y in 0..level.height {
                for x in 0..level.width {
                    for f in 0..2 {
                        let d = field.at(x, y, f == 0);
                        let sep = if (y | x | f) == 0 { "" } else { "," };
                        write!(line, "{sep}{}", if d >= RelaxedDistance::UNREACHABLE { -1 } else { d })?;
                    }
                }
            }

            line.push_str("]}");
            write_line(&mut writer, &line)?;
        }
    }

    writer.flush()?;
    Ok(0)
}

/// C# `TextWriter.WriteLine`: the line and `Environment.NewLine`.
fn write_line(writer: &mut Box<dyn Write>, line: &str) -> std::io::Result<()> {
    writer.write_all(line.as_bytes())?;
    writer.write_all(NEWLINE.as_bytes())
}
