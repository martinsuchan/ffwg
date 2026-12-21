use ff2solve::codec::Codec;
use ff2solve::estimate::Estimate;
use ff2solve::improve::Improver;
use ff2solve::layers::{LayerOptions, LayerSearch};
use ff2solve::level::{Kind, Level, Species, Weight, ff2_root, load_all};
use ff2solve::memory::{GB, MemoryGuard, group};
use ff2solve::physics::{Outcome, Rules};
use ff2solve::reference;
use ff2solve::search::{End, Finish, MOST_MOVES, Options, Progress, Search};
use ff2solve::solution::{self, Move};
use ff2solve::store;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: ff2solve <command> <rooms> [options]
  rooms: a name, a number, a range 1-20, or several of these with commas
  solve    shortest solution by A*, or the bound it got to
           --again  also rooms whose solution is proven to be a shortest one
           --any  solutions need not collect all stars
           --weight Q  quarters of the estimate to use; above 4 quick, but not shortest
           --max-moves N  --max-states N  --time SECONDS
           --layers  search by layers instead: a few bytes per state, but nothing is known
                     before the end. Within one move less than the best known solution, or N
           --forget  with --layers: when the table is full, forget the oldest states
           --table GB  with --layers: make the table in this size at once
  improve  shorten the best known solution
           --whole STATES  for a search over the whole room near the known path
           --time SECONDS per room (60)  --rounds N  stop after so many without a gain  --from FILE
           Windows searched are kept in ff2/windows, so that the next run skips them.
           --no-windows  neither read nor write them  --forget-windows  begin that file anew
  verify   replay the stored solutions
           --forget-bounds  set every bound back to 0, after a mistake in the rules was fixed
  moves    write the solutions as keys to press in the game, to solutions/moves (all rooms)
  info     what is in the rooms and what is known of them
  play     draw one room after some moves: play <room> [\"0LLU 1R\"], or --at N for the state
           after N moves of the stored solution
  common:  --memory auto|max|off|GB  --threads N  --quiet
           --solutions FOLDER  --no-record";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

struct Args<'a> {
    rest: Vec<&'a str>,
    options: Vec<(&'a str, &'a str)>,
    flags: Vec<&'a str>,
}

impl<'a> Args<'a> {
    fn parse(args: &'a [String], flags: &[&str]) -> Result<Args<'a>, String> {
        let mut out = Args {
            rest: Vec::new(),
            options: Vec::new(),
            flags: Vec::new(),
        };
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if flags.contains(&a.as_str()) {
                out.flags.push(a);
            } else if a.starts_with("--") {
                out.options
                    .push((a, it.next().ok_or(format!("{a} needs a value"))?));
            } else {
                out.rest.push(a);
            }
        }
        Ok(out)
    }

    fn get(&self, name: &str) -> Option<&'a str> {
        self.options
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| *v)
    }

    fn number<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, String> {
        self.get(name)
            .map(|v| v.parse().map_err(|_| format!("bad {name} {v}")))
            .transpose()
    }

    fn has(&self, flag: &str) -> bool {
        self.flags.contains(&flag)
    }
}

fn find(name: &str) -> Result<Vec<Level>, String> {
    let all = load_all();
    if all.is_empty() {
        return Err("no levels; run ff2/tools/extract_levels.py first".into());
    }
    let mut out = Vec::new();
    for part in name.split(',') {
        let range = part
            .split_once('-')
            .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
        let (from, to): (u32, u32) = match (range, part.parse()) {
            (Some(r), _) => r,
            (None, Ok(n)) => (n, n),
            _ => (1, 0),
        };
        let wanted = |l: &&Level| {
            l.name.eq_ignore_ascii_case(part) || l.number.is_some_and(|n| (from..=to).contains(&n))
        };
        let before = out.len();
        out.extend(all.iter().filter(wanted).cloned());
        if out.len() == before {
            return Err(format!("no level {part}"));
        }
    }
    Ok(out)
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(command) = args.first() else {
        return Err(USAGE.into());
    };
    let a = Args::parse(
        &args[1..],
        &[
            "--any",
            "--quiet",
            "--no-record",
            "--again",
            "--forget-bounds",
            "--layers",
            "--forget",
            "--no-windows",
            "--forget-windows",
        ],
    )?;
    if let Some(n) = a.number("--threads")? {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global()
            .map_err(|e| e.to_string())?;
    }
    match command.as_str() {
        "solve" => solve(&a),
        "improve" => improve(&a),
        "verify" => verify(&a),
        "moves" => moves(&a),
        "info" => info(&a),
        "play" => play(&a),
        _ => Err(format!("unknown command {command}")),
    }
}

fn solve(a: &Args) -> Result<(), String> {
    let guard = MemoryGuard::parse(a.get("--memory").unwrap_or("auto"))?;
    for level in find(a.rest.first().ok_or("which level?")?)? {
        if !a.has("--again") && store::read(&folder(a), &level)?.proven(&level) {
            continue;
        }
        let level = Arc::new(level);
        let rules = Rules::new(level.clone())?;
        if rules.start_outcome != Outcome::Rest {
            return Err(format!("{}: starts {:?}", level.name, rules.start_outcome));
        }
        let codec = Codec::new(&rules)?;
        let all_stars = !a.has("--any");
        let estimate = Estimate::new(&rules, &codec, all_stars);
        let aim = Finish {
            estimate: &estimate,
            all_stars,
        };
        let report = |p: &Progress| {
            eprint!(
                "\r  f {} expanded {} states {} layouts {} {:.1} GB {:.0} s   ",
                p.f,
                group(p.expanded),
                group(p.states),
                group(p.layouts),
                p.bytes as f64 / (1u64 << 30) as f64,
                p.seconds
            );
        };
        // Only solutions shorter than the known one are of interest. If there are none, that one
        // is proven.
        let known = store::read(&folder(a), &level)?;
        let below = (known.complete(&level) && all_stars).then(|| known.moves.len() as u32 - 1);
        let max_moves = a.number("--max-moves")?.or(below).or(level.max_moves);
        let time = a.number("--time")?.map(Duration::from_secs);
        let options = Options {
            guard: guard.as_ref(),
            max_moves: max_moves.unwrap_or(MOST_MOVES).min(MOST_MOVES),
            max_states: a.number("--max-states")?.unwrap_or(usize::MAX),
            time,
            weight: a.number("--weight")?.unwrap_or(4),
            progress: (!a.has("--quiet")).then_some(&report),
            ..Options::default()
        };
        let layers = a.has("--layers");
        let r = if layers {
            let max_moves = max_moves.ok_or(format!(
                "{}: no solution known, --layers needs --max-moves",
                level.name
            ))?;
            let gb = a.number::<f64>("--table")?;
            let options = LayerOptions {
                guard: guard.as_ref(),
                max_moves: max_moves.min(MOST_MOVES),
                max_states: options.max_states as u64,
                time,
                // Nothing shorter than the known solution is expected.
                tracked: below.is_none_or(|b| max_moves > b),
                table: gb.map(|n| (n * GB as f64) as u64),
                forget: a.has("--forget"),
                progress: options.progress,
                ..LayerOptions::default()
            };
            LayerSearch::new(&rules, &codec, options)?
                .run(&rules.start, &aim)
                .report
        } else {
            Search::new(&rules, &codec, &aim).run(&rules.start, &options)
        };
        let p = r.progress;
        // The bound holds for solutions with all stars, also when others were looked for.
        let exact = options.weight == 4 || r.end == End::Exhausted;
        let bound = if exact { r.bound } else { 0 };
        // Before its end a search by layers knows no more than how many moves it has tried.
        let stopped = layers && matches!(r.end, End::Stopped(_));
        if !a.has("--no-record") && !stopped {
            let moves: &[Move] = match &r.end {
                End::Found(m) => m,
                _ => &[],
            };
            let effort = (bound > 0).then_some(store::Effort {
                expanded: p.expanded,
                stored: p.states,
                seconds: p.seconds,
                bytes: p.bytes,
                growth: r.growth,
                layers,
            });
            store::record(&folder(a), &level, moves, bound, effort)?;
        }
        let what = match &r.end {
            End::Found(moves) => {
                let v =
                    solution::verify(&level, moves).map_err(|e| format!("{}: {e}", level.name))?;
                format!(
                    "solved {} moves, {} stars\n     {}",
                    v.moves,
                    v.stars,
                    solution::format(moves)
                )
            }
            End::Exhausted if Some(options.max_moves) == below => {
                format!("{} moves proven shortest", known.moves.len())
            }
            End::Exhausted => format!("no solution within {} moves", options.max_moves),
            End::Stopped(why) => format!("stopped ({why})"),
        };
        println!(
            "{:>3} {:<22} bound {bound:>3} f {:>3} states {:>11} expanded {:>11} layouts {:>9} {:>6.1} s {:>6.0} MB key {}+{} bits: {what}",
            level.number.unwrap_or(0),
            level.name,
            p.f,
            group(p.states),
            group(p.expanded),
            group(p.layouts),
            p.seconds,
            p.bytes as f64 / (1 << 20) as f64,
            codec.critter_bits,
            codec.layout_bytes * 8,
        );
    }
    Ok(())
}

fn folder(a: &Args) -> PathBuf {
    a.get("--solutions")
        .map_or_else(store::folder, PathBuf::from)
}

/// The solution to start from: the one in the given file, the stored one, or the one in the
/// player's profile.
fn known(a: &Args, level: &Level) -> Result<Vec<Move>, String> {
    if let Some(file) = a.get("--from") {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let text = text.replace('\r', "");
        // The files of stored solutions start with a head.
        let moves = match text.split_once("\n\n") {
            Some((head, moves)) if head.contains(": ") => moves,
            _ => &text,
        };
        return solution::parse(moves);
    }
    let best = store::read(&folder(a), level)?;
    if best.complete(level) {
        return Ok(best.moves);
    }
    let path = ff2_root().join("tests-data/profile-solutions.json");
    let text = std::fs::read_to_string(path).unwrap_or("{}".into());
    let all: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    solution::parse(all[&level.name]["solution"].as_str().unwrap_or(""))
}

fn improve(a: &Args) -> Result<(), String> {
    let guard = MemoryGuard::parse(a.get("--memory").unwrap_or("auto"))?;
    let records = store::hall_of_fame();
    for level in find(a.rest.first().ok_or("which level?")?)? {
        let stored = store::read(&folder(a), &level)?;
        if stored.proven(&level) {
            continue;
        }
        let level = Arc::new(level);
        let rules = Rules::new(level.clone())?;
        let codec = Codec::new(&rules)?;
        let mut improver = Improver::new(&rules, &codec, true);
        improver.guard = guard.as_ref();
        let time = a.number("--time")?.unwrap_or(60);
        improver.deadline = Some(Instant::now() + Duration::from_secs(time));
        let start = known(a, &level)?;
        let path = match improver.path(&start) {
            Ok(p) => p,
            Err(e) => {
                // The known solution misses stars. Detours may collect them, or the same plan
                // carried out otherwise.
                let mut any = Improver::new(&rules, &codec, false);
                any.guard = guard.as_ref();
                any.deadline = improver.deadline;
                let mut path = any.path(&start);
                while let Ok(p) = &path
                    && p.last_stars != 0
                    && let Some(better) = any.add_star(p, 300_000)
                {
                    path = Ok(better);
                }
                if let Ok(p) = &path
                    && p.last_stars != 0
                    && let Some(better) = (any.with_all_stars(p, 4, 60_000_000))
                        .or_else(|| any.with_all_stars(p, 12, 200_000_000))
                {
                    path = Ok(better);
                }
                match path.and_then(|p| improver.path(&p.moves)) {
                    Ok(p) => p,
                    Err(_) => {
                        println!("{:>3} {:<22} {e}", level.number.unwrap_or(0), level.name);
                        continue;
                    }
                }
            }
        };
        let began = Instant::now();
        let first = path.len();
        let quiet = a.has("--quiet");
        if !a.has("--no-windows") {
            let file = ff2_root().join("windows").join(store::file_name(&level));
            match improver.remember(&file, a.has("--forget-windows")) {
                Ok(said) if !quiet => println!("    windows searched before: {said}"),
                Ok(_) => {}
                Err(e) => eprintln!("{}: {e}", level.name),
            }
        }
        let mut last = first;
        let path = improver.improve(
            path,
            a.number("--rounds")?.unwrap_or(1000),
            &[20_000, 100_000, 500_000],
            a.number("--whole")?.unwrap_or(20_000_000),
            |p, how| {
                if !quiet {
                    let t = began.elapsed().as_secs_f64();
                    println!("    {t:>7.1} s {last} -> {} {how}", p.len());
                }
                last = p.len();
            },
        );
        if !a.has("--no-record") {
            store::record(&folder(a), &level, &path.moves, 0, None)?;
        }
        let number = level.number.unwrap_or(0);
        let record = records.iter().find(|r| r.0 == number);
        println!(
            "{number:>3} {:<22} {first:>5} -> {:>5}  record {:>5}  {:>6.1} s",
            level.name,
            path.len(),
            record.map_or("-".into(), |r| r.1.to_string()),
            began.elapsed().as_secs_f64(),
        );
    }
    Ok(())
}

/// Writes the stored solutions with all stars in the form of `keys::text`.
fn moves(a: &Args) -> Result<(), String> {
    let levels = match a.rest.first() {
        Some(rooms) => find(rooms)?,
        None => ff2solve::level::load_all(),
    };
    let to = folder(a).join("moves");
    std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut count = 0;
    for level in levels {
        let r = store::read(&folder(a), &level)?;
        if !r.complete(&level) {
            continue;
        }
        let name = store::file_name(&level);
        let mut text = ff2solve::keys::text(&level, &r.moves)?;
        text += &format!("\n# {}: {} moves", level.name, r.moves.len());
        text += match r.proven(&level) {
            true => ", shortest, proven\n",
            false => ", best known to us, not proven shortest\n",
        };
        std::fs::write(to.join(&name), text).map_err(|e| format!("{name}: {e}"))?;
        count += 1;
    }
    println!("{count} solutions written to {}", to.display());
    Ok(())
}

fn verify(a: &Args) -> Result<(), String> {
    let (mut good, mut bad, mut forgotten) = (0, 0, 0);
    for level in find(a.rest.first().unwrap_or(&"1-112"))? {
        let r = store::read(&folder(a), &level)?;
        if a.has("--forget-bounds") && store::forget_bound(&folder(a), &level)? {
            forgotten += 1;
        }
        if r.moves.is_empty() {
            continue;
        }
        match solution::verify(&level, &r.moves) {
            Ok(v) if v.stars == r.stars => good += 1,
            Ok(v) => {
                bad += 1;
                println!(
                    "{}: {} stars, the file says {}",
                    level.name, v.stars, r.stars
                );
            }
            Err(e) => {
                bad += 1;
                println!("{}: {e}", level.name);
            }
        }
    }
    println!("{good} solutions replayed, {bad} wrong");
    if forgotten > 0 {
        println!("{forgotten} bounds set back to 0");
    }
    if bad > 0 {
        return Err("some solutions do not work".into());
    }
    Ok(())
}

fn info(a: &Args) -> Result<(), String> {
    println!(" no room                   size  critters  items stars  moves at least");
    for level in find(a.rest.first().unwrap_or(&"1-112"))? {
        let r = store::read(&folder(a), &level)?;
        let critters: String = (level.critters.iter())
            .filter_map(|&c| level.objects[c].critter.map(Species::letter))
            .collect();
        let items = (level.objects.iter())
            .filter(|o| o.kind == Kind::Item && !matches!(o.weight, Weight::None | Weight::Static))
            .count();
        println!(
            "{:>3} {:<22} {:>2}x{:<2}  {critters:<8} {items:>6} {:>5}  {:>5} {:>8}",
            level.number.unwrap_or(0),
            level.name,
            level.width,
            level.height,
            level.stars(),
            r.moves.len(),
            r.at_least,
        );
    }
    Ok(())
}

/// Draws the room: `#` wall, `*` star, critters by their number, items `A` to `Z`, `a` to `z`.
fn play(a: &Args) -> Result<(), String> {
    let level = &find(a.rest.first().ok_or("which level?")?)?[0];
    let mut moves = match a.rest.get(1) {
        Some(text) => solution::parse(text)?,
        None => store::read(&folder(a), level)?.moves,
    };
    if a.rest.len() < 2 {
        moves.truncate(a.number("--at")?.unwrap_or(usize::MAX));
    }
    let mut room = reference::Room::new(level);
    for (k, &(c, d)) in moves.iter().enumerate() {
        if c as usize >= level.critters.len() {
            return Err(format!("there is no critter {c}"));
        }
        let outcome = room.step(c as usize, d);
        if outcome != reference::Outcome::Rest {
            println!("move {} ({c}{}): {outcome:?}", k + 1, d.letter());
            break;
        }
    }
    let mut out = vec![vec!['.'; level.width as usize]; level.height as usize];
    let mut names = ('A'..='Z').chain('a'..='z').cycle();
    let mut order: Vec<(bool, usize, char)> = Vec::new();
    for (i, o) in level.objects.iter().enumerate() {
        let sign = match o.kind {
            _ if o.is_star() => '*',
            Kind::Wall => '#',
            Kind::Item => names.next().unwrap(),
            Kind::Critter => {
                let number = level.critters.iter().position(|&c| c == i).unwrap();
                (b'0' + number as u8) as char
            }
        };
        order.push((!o.is_star(), i, sign));
    }
    // Stars first: whatever is on them covers them.
    order.sort();
    for (_, i, sign) in order.into_iter().filter(|&(_, i, _)| room.body[i].placed) {
        for &(dx, dy) in &level.objects[i].cells {
            let (x, y) = (room.body[i].x + dx, room.body[i].y + dy);
            if (0..level.width).contains(&x) && (0..level.height).contains(&y) {
                out[y as usize][x as usize] = sign;
            }
        }
    }
    for row in out {
        println!("{}", row.into_iter().collect::<String>());
    }
    println!("{} moves, {} stars left", room.moves, room.stars_left());
    Ok(())
}
