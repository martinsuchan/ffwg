//! Reads a solution off the pictures of its playback: `ff2/tools/video_solution.py` cuts them.
//!
//! `transcribe <room> <frames.rgb> [--beam N] [--out FILE]`
//! `transcribe <room> <solution.txt> --store`: put a solution read earlier into `solutions/`.
//!
//! The file holds the room before the first move and after every move, each `CELL` pixels per
//! cell, RGB. For each move every critter and direction is tried in the simulator, and the rooms
//! whose looks agree best with the pictures so far are kept.

use std::io::Read;

use ff2solve::level::{Dir, Kind, Level, Species, load_all};
use ff2solve::reference::{Outcome, Room};
use ff2solve::solution::{self, Move};
use ff2solve::store;

const CELL: usize = 8;
const PIXELS: usize = CELL * CELL * 3;
/// Cost of a cell we know nothing about, and the most that one cell can cost.
const UNKNOWN: u32 = 14 * PIXELS as u32;
const WORST: u32 = 60 * PIXELS as u32;

type Tile = [u8; PIXELS];

fn tile(frame: &[u8], width: usize, x: usize, y: usize) -> Tile {
    let mut out = [0; PIXELS];
    let row = width * CELL * 3;
    for k in 0..CELL {
        let at = (y * CELL + k) * row + x * CELL * 3;
        out[k * CELL * 3..(k + 1) * CELL * 3].copy_from_slice(&frame[at..at + CELL * 3]);
    }
    out
}

fn mirrored(t: &Tile) -> Tile {
    let mut out = [0; PIXELS];
    for y in 0..CELL {
        for x in 0..CELL {
            let (a, b) = ((y * CELL + x) * 3, (y * CELL + CELL - 1 - x) * 3);
            out[a..a + 3].copy_from_slice(&t[b..b + 3]);
        }
    }
    out
}

fn difference(a: &Tile, b: &Tile) -> u32 {
    let sum: u32 = a.iter().zip(b).map(|(&p, &q)| p.abs_diff(q) as u32).sum();
    sum.min(WORST)
}

/// How objects looked at the start, and what is behind them where it has been seen.
struct Looks {
    /// For each object its cells: place in the shape, picture, and mirrored picture.
    objects: Vec<Vec<((i32, i32), Tile, Tile)>>,
    back: Vec<Option<Tile>>,
}

/// Which picture belongs to each cell of the board; `None` is bare background.
fn drawing<'a>(looks: &'a Looks, start: &Room, room: &Room) -> Vec<Option<&'a Tile>> {
    let level = room.level;
    let mut out = vec![None; (level.width * level.height) as usize];
    for (i, cells) in looks.objects.iter().enumerate() {
        let b = &room.body[i];
        if !b.placed {
            continue;
        }
        let turned = level.objects[i].kind == Kind::Critter && b.look != start.body[i].look;
        for ((x, y), plain, mirror) in cells {
            // A turned critter's shape is the same; its picture is the other way round.
            let (x, y) = (b.x + x, b.y + y);
            if x >= 0 && y >= 0 && x < level.width && y < level.height {
                out[(y * level.width + x) as usize] = Some(if turned { mirror } else { plain });
            }
        }
    }
    out
}

fn cost(looks: &Looks, seen: &[Tile], drawn: &[Option<&Tile>]) -> u64 {
    let cells = seen.iter().zip(drawn).zip(&looks.back);
    cells
        .map(|((s, d), back)| d.or(back.as_ref()).map_or(UNKNOWN, |t| difference(s, t)) as u64)
        .sum()
}

struct Hypothesis<'a> {
    room: Room<'a>,
    moves: Vec<Move>,
    total: u64,
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|k| args[k + 1].clone())
    };
    let [wanted, frames, ..] = &args[..] else {
        return Err("transcribe <room> <frames.rgb> [--beam N] [--out FILE]".into());
    };
    let beam: usize = option("--beam")
        .map_or(Ok(32), |v| v.parse())
        .map_err(|_| "bad --beam")?;
    let level: Level = load_all()
        .into_iter()
        .find(|l| l.name.eq_ignore_ascii_case(wanted) || l.number == wanted.parse().ok())
        .ok_or("no such room; run ff2/tools/extract_levels.py first")?;
    if frames.ends_with(".txt") && args.iter().any(|a| a == "--store") {
        let text = std::fs::read_to_string(frames).map_err(|e| e.to_string())?;
        let text = text.replace('\r', "");
        let (_, moves) = text.split_once("\n\n").ok_or("no moves in the file")?;
        let moves = solution::parse(moves)?;
        let new = store::record(&store::folder(), &level, &moves, 0, None)?;
        println!("{}: {} moves, stored: {new}", level.name, moves.len());
        return Ok(());
    }
    let (w, h) = (level.width as usize, level.height as usize);
    let mut file = std::fs::File::open(frames).map_err(|e| e.to_string())?;
    let mut buffer = vec![0; w * h * PIXELS];
    let mut next = |buffer: &mut Vec<u8>| -> Option<Vec<Tile>> {
        file.read_exact(buffer).ok()?;
        Some((0..w * h).map(|k| tile(buffer, w, k % w, k / w)).collect())
    };

    let first = next(&mut buffer).ok_or("no pictures")?;
    let start = Room::new(&level);
    let mut looks = Looks {
        objects: Vec::new(),
        back: vec![None; w * h],
    };
    let mut covered = vec![false; w * h];
    for (i, o) in level.objects.iter().enumerate() {
        let b = &start.body[i];
        let mut cells = Vec::new();
        for &(x, y) in &o.cells {
            let (bx, by) = (b.x + x, b.y + y);
            if b.placed && bx >= 0 && by >= 0 && bx < level.width && by < level.height {
                let k = by as usize * w + bx as usize;
                covered[k] = true;
                cells.push(((x, y), first[k], mirrored(&first[k])));
            }
        }
        // The mirrored picture of a cell belongs to the cell on the other side of the critter.
        if o.kind == Kind::Critter {
            let width = o.cells.iter().map(|c| c.0).max().unwrap_or(0);
            let plain: Vec<_> = cells.iter().map(|c| (c.0, c.1)).collect();
            for c in &mut cells {
                let other = (width - c.0.0, c.0.1);
                if let Some(p) = plain.iter().find(|p| p.0 == other) {
                    c.2 = mirrored(&p.1);
                }
            }
        }
        looks.objects.push(cells);
    }
    for k in 0..w * h {
        if !covered[k] {
            looks.back[k] = Some(first[k]);
        }
    }

    let critters = level.critters.len();
    let mut open = vec![Hypothesis {
        room: start.clone(),
        moves: Vec::new(),
        total: 0,
    }];
    let (mut n, mut closest) = (0, u64::MAX);
    while let Some(seen) = next(&mut buffer) {
        n += 1;
        let mut found: Vec<(u64, Hypothesis)> = Vec::new();
        for hypothesis in &open {
            for c in 0..critters {
                let species = level.objects[level.critters[c]].critter.unwrap();
                for d in Dir::ALL {
                    if species.is_crab() && matches!(d, Dir::Up | Dir::Down) {
                        continue;
                    }
                    if species == Species::Snail && matches!(d, Dir::Up | Dir::Down) {
                        continue;
                    }
                    let mut room = hypothesis.room.clone();
                    let outcome = room.step(c, d);
                    if !matches!(outcome, Outcome::Rest | Outcome::Solved) {
                        continue;
                    }
                    let here = cost(&looks, &seen, &drawing(&looks, &start, &room));
                    let total = hypothesis.total + here;
                    match found.iter_mut().find(|f| f.1.room.same_places(&room)) {
                        Some(f) if f.1.total <= total => {}
                        other => {
                            let mut moves = hypothesis.moves.clone();
                            moves.push((c as u8, d));
                            let new = (here, Hypothesis { room, moves, total });
                            match other {
                                Some(f) => *f = new,
                                None => found.push(new),
                            }
                        }
                    }
                }
            }
        }
        if found.is_empty() {
            return Err(format!("no move is possible at {n}; try a larger --beam"));
        }
        found.sort_by_key(|f| f.1.total);
        found.truncate(beam);
        closest = found[0].0;
        // What the best room leaves bare shows the background.
        let drawn = drawing(&looks, &start, &found[0].1.room);
        let bare: Vec<usize> = (0..w * h).filter(|&k| drawn[k].is_none()).collect();
        for k in bare {
            looks.back[k] = Some(seen[k]);
        }
        open = found.into_iter().map(|f| f.1).collect();
        if n % 100 == 0 {
            println!(
                "move {n}: cost per cell {}",
                closest / (w * h * PIXELS) as u64
            );
        }
    }

    println!(
        "{n} moves read, last picture differs by {}",
        closest / (w * h * PIXELS) as u64
    );
    let solved = open.iter().filter(|o| o.room.outcome() == Outcome::Solved);
    let Some(best) = solved.min_by_key(|o| (o.room.stars_left(), o.total)) else {
        let stars = open[0].room.stars_left();
        return Err(format!(
            "not solved at the end ({stars} stars left in the best room)"
        ));
    };
    let verdict = solution::verify(&level, &best.moves)?;
    let (_, free) = solution::replay(&level, &best.moves)?;
    let free: usize = free.iter().map(Vec::len).sum();
    println!(
        "{}: solved in {} moves with {} of {} stars; uncounted presses needed: {free}",
        level.name,
        verdict.moves,
        verdict.stars,
        level.stars()
    );
    if let Some(out) = option("--out") {
        let text = format!(
            "room: {} {}\nmoves: {}\nstars: {} of {}\n\n{}\n",
            level.number.unwrap_or(0),
            level.name,
            verdict.moves,
            verdict.stars,
            level.stars(),
            solution::format(&best.moves)
        );
        if let Some(folder) = std::path::Path::new(&out).parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        std::fs::write(&out, text).map_err(|e| e.to_string())?;
    }
    Ok(())
}
