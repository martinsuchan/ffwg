//! `ffsolve ladder <level>` (Program.cs `Ladder`): the ladder experiment
//! (solver/docs/030). Per start, the growing windows searched fresh, one A*
//! each, against one incremental search on a single state table.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ff_physics::Corpus;
use ff_search::window_optimizer::{LadderRung, LadderStart, WindowOptimizer, WindowOptions, WindowOutcome};

use crate::cli::{
    CommandResult, NEWLINE, has_flag, pad_left, pad_right, parse_double, parse_int, parse_int_strict, parse_long,
    read_all_text, read_saved_moves, take_option,
};
use crate::format::{custom, fixed, n0};
use crate::known_window::KnownWindow;
use crate::{errln, outln};

pub(crate) fn ladder(corpus: &Corpus, args: &[String]) -> CommandResult {
    if args.len() < 2 {
        errln!("ladder needs a level name");
        return Ok(2);
    }

    let name = args[1].clone();
    let window = take_option(args, "--window").and_then(parse_int).unwrap_or(32);
    let grow = take_option(args, "--grow").and_then(parse_int).map_or(4, |g| g.max(1));
    let max_window = take_option(args, "--max-window").and_then(parse_int).unwrap_or(window + 4 * grow);
    let node_limit =
        take_option(args, "--nodes").and_then(parse_long).map_or(i64::MAX, |n| if n <= 0 { i64::MAX } else { n });
    let threads = take_option(args, "--threads").and_then(parse_int).map_or(1, |t| t.max(1));
    let window_seconds = take_option(args, "--window-seconds").and_then(parse_int).map_or(0, |s| s.max(0));
    let window_gb = parse_double(take_option(args, "--window-memory")).unwrap_or(0.0);
    let starts_text = take_option(args, "--starts");
    let every = take_option(args, "--every").and_then(parse_int).map_or(0, |e| e.max(1));
    let from = take_option(args, "--from");
    let log_path = take_option(args, "--log");
    let mut moves = take_option(args, "--moves").unwrap_or("").to_string();
    let store_pruned = has_flag(args, "--store-pruned");

    let level = Arc::new(corpus.load_level(&name)?);
    if moves.is_empty()
        && let Some(from) = from
    {
        moves = read_saved_moves(&read_all_text(from)?).unwrap_or_default();
    }

    if moves.is_empty() {
        match corpus.try_read_solution(&name) {
            Some(m) => moves = m,
            None => {
                errln!("no solution for {name} - pass --moves or --from");
                return Ok(2);
            }
        }
    }

    let len = moves.chars().count() as i32;
    let mut starts: Vec<i32> = match starts_text {
        Some(text) => {
            text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(parse_int_strict).collect::<Result<_, _>>()?
        }
        None => {
            let step = if every == 0 { 40 } else { every }.max(1);
            let count = (len - window) / step + 1;
            (0..count.max(0)).map(|k| k * step).collect()
        }
    };
    starts.retain(|&s| s >= 0 && s + window <= len);

    let options = WindowOptions {
        node_limit,
        threads,
        window_time_limit: if window_seconds > 0 { Some(Duration::from_secs(window_seconds as u64)) } else { None },
        window_memory_limit: if window_gb > 0.0 { Some((window_gb * 1024.0 * 1024.0 * 1024.0) as i64) } else { None },
        ..WindowOptions::default()
    };

    outln!(
        "{name}: {len} moves, {} start(s), windows {window}..{max_window} by {grow}, {threads} thread(s){}{}{}{}",
        starts.len(),
        if window_seconds > 0 { format!(", {window_seconds} s") } else { String::new() },
        if window_gb > 0.0 { format!(", {} GB", custom(window_gb, 0, 2)) } else { String::new() },
        if window_seconds > 0 || window_gb > 0.0 { " per window (per ladder for the incremental one)" } else { "" },
        if store_pruned { ", the ladder stores pruned children" } else { "" }
    );

    let log = match log_path {
        Some(path) => {
            let fresh = std::fs::metadata(path).map_or(true, |m| m.len() == 0);
            let mut file = OpenOptions::new().create(true).append(true).open(path)?;
            if fresh {
                write!(
                    file,
                    "level;start;window;mode;outcome;bound;shortcut;expanded;skipped;rescored;stored;seconds{NEWLINE}"
                )?;
            }
            Some(file)
        }
        None => None,
    };

    let log = Arc::new(Mutex::new(log));
    let mismatches = Arc::new(AtomicI32::new(0));
    let done = {
        let log = Arc::clone(&log);
        let mismatches = Arc::clone(&mismatches);
        let name = name.clone();
        move |r: &LadderStart| {
            // C#'s lock (gate): the log's lock serialises the reports.
            let mut log = log.lock().unwrap();
            outln!("start {}:", r.start);
            for k in 0..r.fresh.len().max(r.incremental.len()) {
                let f = r.fresh.get(k);
                let c = r.incremental.get(k);
                let searched =
                    |x: &LadderRung| matches!(x.outcome, WindowOutcome::NoShortcut | WindowOutcome::Shortcut);
                let comparable = matches!((f, c), (Some(f), Some(c)) if searched(f) && searched(c));
                let same = !comparable || {
                    let (f, c) = (f.unwrap(), c.unwrap());
                    f.outcome == c.outcome
                        && f.bound == c.bound
                        && f.shortcut.as_ref().map(|s| s.len()) == c.shortcut.as_ref().map(|s| s.len())
                };
                if !same {
                    mismatches.fetch_add(1, Ordering::SeqCst);
                }

                outln!(
                    "  {}  fresh {}  | ladder {}{}",
                    pad_left(&f.or(c).unwrap().window.to_string(), 3),
                    cell(f, false),
                    cell(c, true),
                    if same { "" } else { "  MISMATCH" }
                );
                if let Some(file) = log.as_mut() {
                    for (x, mode) in [(f, "fresh"), (c, "ladder")] {
                        if let Some(x) = x {
                            // Best effort as C#'s AutoFlush writer: an I/O error here would throw there.
                            write!(
                                file,
                                "{name};{};{};{mode};{};{};{};{};{};{};{};{}{NEWLINE}",
                                r.start,
                                x.window,
                                KnownWindow::name(x.outcome),
                                x.bound,
                                x.shortcut.as_ref().map_or(String::new(), |s| s.len().to_string()),
                                x.expanded,
                                x.skipped,
                                x.rescored,
                                x.stored,
                                fixed(x.seconds, 2)
                            )
                            .expect("writing the ladder log");
                        }
                    }
                }
            }
        }
    };

    let sw = Instant::now();
    let results = WindowOptimizer::new(Arc::clone(&level), None).ladder(
        &moves,
        &starts,
        window,
        grow,
        max_window,
        &options,
        Some(Arc::new(done)),
        store_pruned,
    )?;
    drop(log.lock().unwrap().take());

    // Totals over the rungs both modes reached, so a limit hit by one only does not skew them.
    let (mut fresh_nodes, mut ladder_nodes, mut rescored, mut skipped, mut fresh_stored, mut ladder_stored) =
        (0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
    let (mut fresh_secs, mut ladder_secs) = (0.0f64, 0.0f64);
    for r in &results {
        let both = r.fresh.len().min(r.incremental.len());
        for k in 0..both {
            fresh_nodes += r.fresh[k].expanded;
            fresh_secs += r.fresh[k].seconds;
            ladder_nodes += r.incremental[k].expanded;
            rescored += r.incremental[k].rescored;
            skipped += r.incremental[k].skipped;
            ladder_secs += r.incremental[k].seconds;
        }

        if both > 0 {
            // The memory each needs: the largest table of the fresh windows, the ladder's last.
            fresh_stored += r.fresh[..both].iter().map(|x| x.stored as i64).max().unwrap_or(0);
            ladder_stored += r.incremental[both - 1].stored as i64;
        }
    }

    outln!();
    outln!(
        "rungs reached by both: fresh {} expansions in {} s; ladder {} expansions (+{} skipped, {} re-scored) in {} s",
        n0(fresh_nodes),
        fixed(fresh_secs, 1),
        n0(ladder_nodes),
        n0(skipped),
        n0(rescored),
        fixed(ladder_secs, 1)
    );
    let mismatches = mismatches.load(Ordering::SeqCst);
    if fresh_nodes > 0 && fresh_secs > 0.0 {
        outln!(
            "ladder: {} % of the expansions, {} % of the time; tables {} % of the fresh windows' largest; {mismatches} mismatch(es); {} s wall",
            fixed(100.0 * ladder_nodes as f64 / fresh_nodes as f64, 0),
            fixed(100.0 * ladder_secs / fresh_secs, 0),
            fixed(100.0 * ladder_stored as f64 / fresh_stored.max(1) as f64, 0),
            fixed(sw.elapsed().as_secs_f64(), 0)
        );
    }

    Ok(if mismatches == 0 { 0 } else { 1 })
}

/// One mode's cell of a rung's line (C#'s local `Cell`).
fn cell(x: Option<&LadderRung>, incremental: bool) -> String {
    let Some(x) = x else {
        return "-".to_string();
    };

    format!(
        "{} {} {}{} {} s",
        pad_right(KnownWindow::name(x.outcome), 12),
        pad_left(&x.bound.to_string(), 3),
        pad_left(&n0(x.expanded), 13),
        if incremental {
            format!(" +{} skip {} rescore", pad_left(&n0(x.skipped), 11), pad_left(&n0(x.rescored), 11))
        } else {
            String::new()
        },
        pad_left(&fixed(x.seconds, 1), 7)
    )
}
