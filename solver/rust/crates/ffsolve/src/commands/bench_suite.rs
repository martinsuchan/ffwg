//! `ffsolve bench --suite` (Program.cs `BenchSuite`): wall clock of fixed,
//! node-limited plain A* searches, to compare builds - and, for the port, Rust
//! against C#.
//!
//! The workloads are start, wc, cannons, wreck (20,000,000-node cap), society
//! (1,500,000) and library (2,000,000); `--quick` runs start and cannons. Time
//! is the best of `--reps` solves (the solve's own elapsed time: solver
//! construction and reduction excluded, as in C#). Bytes per state is
//! [`Solver::memory_bytes`] / stored states.
//!
//! `--out` writes `level;expanded;stored;seconds;bytesPerState;f` under a
//! `# <runtime>` line, the C# format; `--compare` reads such a file (C#'s or
//! ours). Deviation: besides the expansion count and f that C# flags, the
//! comparison also flags a different stored count, and ends with a one-line
//! verdict on whether every count matched.

use std::path::Path;
use std::sync::Arc;

use ff_physics::Corpus;
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{SolveOptions, SolveResult, Solver};

use super::solve::processor_count;
use crate::cli::{CommandResult, has_flag, pad_left, pad_right, parse_int, take_option};
use crate::format::{fixed, n0};
use crate::outln;

struct Row {
    level: String,
    expanded: i64,
    stored: i64,
    seconds: f64,
    bytes_per_state: f64,
    f: i32,
}

/// The runtime line: compiler version and build profile (C# prints
/// `.NET 11.0.1 JIT`).
fn runtime_name() -> String {
    format!("Rust {} {}", env!("FFSOLVE_RUSTC_VERSION"), if cfg!(debug_assertions) { "debug" } else { "release" })
}

pub(crate) fn bench_suite(corpus: &Corpus, args: &[String]) -> CommandResult {
    let reps = take_option(args, "--reps").and_then(parse_int).map_or(3, |r| r.max(1));
    let threads = take_option(args, "--threads").and_then(parse_int).map_or(1, |t| t.max(1));
    let out_path = take_option(args, "--out");
    let compare_path = take_option(args, "--compare");
    let quick = has_flag(args, "--quick");
    let detect_stuck = !has_flag(args, "--no-stuck");
    let stuck_distances = !has_flag(args, "--no-stuck-dist");
    let merge_identical = !has_flag(args, "--no-merge");
    let skip_reversals = !has_flag(args, "--no-skip-reversals");

    let suite: &[(&str, i64)] = if quick {
        &[("start", 0), ("cannons", 0)]
    } else {
        &[("start", 0), ("wc", 0), ("cannons", 0), ("wreck", 0), ("society", 1_500_000), ("library", 2_000_000)]
    };

    let runtime = format!(
        "{}, {threads} thread{}{}{}{}",
        runtime_name(),
        if threads == 1 { "" } else { "s" },
        if detect_stuck { if stuck_distances { "" } else { ", no stuck distances" } } else { ", no stuck" },
        if merge_identical { "" } else { ", no merge" },
        if skip_reversals { "" } else { ", no reversal skip" }
    );
    outln!("bench suite - {runtime}, {} cores, best of {reps}", processor_count());
    outln!(
        "{} {} {} {} {} {} {}",
        pad_right("level", 10),
        pad_left("expanded", 12),
        pad_left("stored", 12),
        pad_left("seconds", 8),
        pad_left("k exp/s", 8),
        pad_left("B/state", 8),
        pad_left("f", 5)
    );

    let mut rows = Vec::new();
    for &(name, nodes) in suite {
        let level = Arc::new(corpus.load_level(name)?);
        let known = corpus.try_read_solution(name);
        let reduction = LevelReduction::verified(&level, known.as_deref())?;
        let options = SolveOptions {
            max_nodes: if nodes > 0 { nodes } else { 20_000_000 },
            threads,
            detect_stuck,
            stuck_distances,
            merge_identical_items: merge_identical,
            skip_reversals,
            ..SolveOptions::default()
        };

        let mut best = f64::MAX;
        let mut result: Option<SolveResult> = None;
        let mut bytes_per_state = 0.0;
        for _ in 0..reps {
            let mut solver = Solver::new(&level, Some(reduction.clone()))?;
            let r = solver.solve(&options);
            let seconds = r.elapsed.as_secs_f64();
            if seconds < best {
                best = seconds;
                bytes_per_state =
                    if r.states_stored > 0 { solver.memory_bytes() as f64 / r.states_stored as f64 } else { 0.0 };
                result = Some(r);
            }
        }

        let result = result.expect("at least one rep");
        outln!(
            "{} {} {} {} {} {} {}",
            pad_right(name, 10),
            pad_left(&n0(result.expanded), 12),
            pad_left(&n0(result.states_stored as i64), 12),
            pad_left(&fixed(best, 2), 8),
            pad_left(&fixed(result.expanded as f64 / best / 1000.0, 0), 8),
            pad_left(&fixed(bytes_per_state, 0), 8),
            pad_left(&result.deepest_f.to_string(), 5)
        );
        rows.push(Row {
            level: name.to_string(),
            expanded: result.expanded,
            stored: result.states_stored as i64,
            seconds: best,
            bytes_per_state,
            f: result.deepest_f,
        });
    }

    if let Some(path) = out_path {
        let mut text = format!("# {runtime}\nlevel;expanded;stored;seconds;bytesPerState;f\n");
        for row in &rows {
            text.push_str(&format!(
                "{};{};{};{};{};{}\n",
                row.level,
                row.expanded,
                row.stored,
                fixed(row.seconds, 3),
                fixed(row.bytes_per_state, 1),
                row.f
            ));
        }

        std::fs::write(path, text)?;
        outln!("written to {path}");
    }

    if let Some(path) = compare_path {
        compare(path, &rows)?;
    }

    Ok(0)
}

struct Before {
    expanded: i64,
    stored: Option<i64>,
    seconds: f64,
    bytes: f64,
    f: i32,
}

fn compare(path: &str, rows: &[Row]) -> Result<(), Box<dyn std::error::Error>> {
    let text = std::fs::read_to_string(path)?;
    let mut before = std::collections::HashMap::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') || line.starts_with("level;") {
            continue;
        }

        let p: Vec<&str> = line.split(';').collect();
        before.insert(
            p[0].to_string(),
            Before {
                expanded: p[1].trim().parse()?,
                stored: p.get(2).and_then(|s| s.trim().parse().ok()),
                seconds: p[3].trim().parse()?,
                bytes: p[4].trim().parse()?,
                f: p.get(5).and_then(|s| s.trim().parse().ok()).unwrap_or(0),
            },
        );
    }

    let first = text.lines().next().unwrap_or("").trim_start_matches(['#', ' ']);
    let file = Path::new(path).file_name().map_or_else(|| path.to_string(), |f| f.to_string_lossy().into_owned());
    outln!();
    outln!("vs {file} ({first})");
    outln!(
        "{} {} {} {}  note",
        pad_right("level", 10),
        pad_left("speed-up", 9),
        pad_left("time", 9),
        pad_left("memory", 9)
    );

    let (mut compared, mut differing) = (0, 0);
    for row in rows {
        let Some(b) = before.get(&row.level) else { continue };
        compared += 1;

        let mut notes = Vec::new();
        if b.expanded != row.expanded {
            notes.push(format!("different search: {} -> {} expansions", n0(b.expanded), n0(row.expanded)));
        }

        if let Some(stored) = b.stored
            && stored != row.stored
        {
            notes.push(format!("stored {} -> {}", n0(stored), n0(row.stored)));
        }

        if b.f > 0 && b.f != row.f {
            notes.push(format!("f {} -> {}", b.f, row.f));
        }

        if !notes.is_empty() {
            differing += 1;
        }

        let speed_up = (b.seconds / b.expanded as f64) / (row.seconds / row.expanded as f64);
        outln!(
            "{} {}x {}x {}x  {}",
            pad_right(&row.level, 10),
            pad_left(&fixed(speed_up, 2), 8),
            pad_left(&fixed(b.seconds / row.seconds, 2), 8),
            pad_left(&fixed(if b.bytes > 0.0 { row.bytes_per_state / b.bytes } else { 0.0 }, 2), 8),
            notes.join(", ")
        );
    }

    outln!();
    if differing == 0 {
        outln!("counts: identical on all {compared} compared level(s) (expanded, stored, f)");
    } else {
        outln!("counts: DIFFERENT on {differing} of {compared} compared level(s)");
    }

    Ok(())
}
