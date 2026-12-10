//! Port of `Micro/MicroBaselineTests.cs`: the hardware-independent
//! performance ratchet. For every (level, variant) the matrix runs, the
//! status, solution length, expansions and stored states are kept in the
//! Rust suite's **own** baseline, `solver/rust/tests-data/micro/micro-baseline.csv`
//! (seeded from the in-scope rows of the C# file, which this never writes),
//! and a run that does worse fails.
//!
//! Regressions fail: expanded or stored above `before * 1.05 + 20`, a longer
//! solution, a solved cell that stops solving, or a cell missing from the
//! baseline. Improvements are printed and pass. After a deliberate change,
//! accept the new numbers with
//!
//! ```text
//! $env:UPDATE_BASELINE=1; cargo test --release -p ff-search --test micro_baseline
//! ```
//!
//! and commit the CSV diff. (`micro_baseline_parity` separately checks exact
//! equality with the C# file.)

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::n0;
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{SolveOptions, Solver};
use ff_testkit::{case, run};

const CLASS: &str = "MicroBaselineTests";

/// Slack before more work counts as a regression: 5% plus a few nodes, for tiny searches.
const TOLERANCE: f64 = 1.05;

const SLACK: i64 = 20;

/// Corpus levels A* proves optimal in a few seconds each (see results.csv).
const CORPUS_LEVELS: [&str; 6] = ["start", "wc", "noground", "submarine", "cannons", "wreck"];

#[derive(Clone, Debug)]
struct Row {
    level: String,
    variant: String,
    status: String,
    length: i32,
    expanded: i64,
    stored: i32,
}

fn baseline_path() -> PathBuf {
    ff_testkit::rust_tests_data_dir().join("micro").join("micro-baseline.csv")
}

fn main() {
    run(vec![case(format!("{CLASS}::MicroBaseline_NoRegression"), no_regression)]);
}

fn no_regression() {
    let mut current: Vec<Row> = Vec::new();
    for level in ff_testkit::micro_levels() {
        for variant in common::variants() {
            // Known-broken cells are not a baseline: they would pin the bug's
            // own numbers (and some are hazardous to run).
            if common::known_bug(level, variant).is_some() {
                continue;
            }

            let r = common::result(level, variant);
            current.push(Row {
                level: level.name.clone(),
                variant: variant.id.to_string(),
                status: common::status_of(&r).to_string(),
                length: r.moves.as_ref().map_or(-1, |m| m.encode_utf16().count() as i32),
                expanded: r.expanded,
                stored: r.states_stored,
            });
        }
    }

    // Real levels with proven optima. Plain A* with the CLI's reduction, so
    // the counts match `ffsolve solve`.
    let corpus: Vec<Row> = std::thread::scope(|scope| {
        let handles: Vec<_> = CORPUS_LEVELS
            .iter()
            .map(|&name| {
                scope.spawn(move || {
                    let level = common::load(name);
                    let reduction = LevelReduction::verified(&level, Some(&common::solution(name))).unwrap();
                    let r = Solver::new(&Arc::clone(&level), Some(reduction)).unwrap().solve(&SolveOptions {
                        max_nodes: 3_000_000,
                        time_limit: Some(Duration::from_secs(300)),
                        ..SolveOptions::default()
                    });
                    Row {
                        level: format!("corpus:{name}"),
                        variant: "astar".to_string(),
                        status: common::status_of(&r).to_string(),
                        length: r.moves.as_ref().map_or(-1, |m| m.encode_utf16().count() as i32),
                        expanded: r.expanded,
                        stored: r.states_stored,
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    current.extend(corpus);

    let path = baseline_path();
    if std::env::var("UPDATE_BASELINE").as_deref() == Ok("1") {
        write(&path, &current);
        println!("baseline rewritten: {} rows -> {}", current.len(), path.display());
        return;
    }

    assert!(path.is_file(), "no baseline yet - create it with UPDATE_BASELINE=1 ({})", path.display());
    let saved: HashMap<(String, String), Row> =
        read(&path).into_iter().map(|r| ((r.level.clone(), r.variant.clone()), r)).collect();

    let mut regressions: Vec<String> = Vec::new();
    let mut improvements: Vec<String> = Vec::new();
    for now in &current {
        let id = format!("{} / {}", now.level, now.variant);
        let Some(before) = saved.get(&(now.level.clone(), now.variant.clone())) else {
            regressions
                .push(format!("{id}: not in the baseline (new level or variant?) - rerun with UPDATE_BASELINE=1"));
            continue;
        };

        if before.status == "solved" && now.status != "solved" {
            regressions.push(format!("{id}: was solved, now '{}'", now.status));
            continue;
        }

        if before.status != "solved" && now.status == "solved" {
            improvements.push(format!("{id}: now solved ({} before)", before.status));
        }

        if now.status == "solved" && before.status == "solved" {
            if now.length > before.length {
                regressions.push(format!("{id}: solution {} -> {} moves", before.length, now.length));
            } else if now.length < before.length {
                improvements.push(format!("{id}: solution {} -> {} moves", before.length, now.length));
            }
        }

        compare(&id, "expanded", before.expanded, now.expanded, &mut regressions, &mut improvements);
        compare(&id, "stored", before.stored as i64, now.stored as i64, &mut regressions, &mut improvements);
    }

    for line in &improvements {
        println!("improved  {line}");
    }

    assert!(
        regressions.is_empty(),
        "{} regressions against {}:\n  {}\n(if intended, accept with UPDATE_BASELINE=1)",
        regressions.len(),
        path.file_name().unwrap().to_string_lossy(),
        regressions.join("\n  ")
    );
}

fn compare(id: &str, what: &str, before: i64, now: i64, regressions: &mut Vec<String>, improvements: &mut Vec<String>) {
    if now as f64 > (before as f64 * TOLERANCE) + SLACK as f64 {
        regressions.push(format!("{id}: {what} {} -> {} (+{})", n0(before), n0(now), percent(before, now)));
    } else if (now as f64) < before as f64 / TOLERANCE - SLACK as f64 {
        improvements.push(format!("{id}: {what} {} -> {} (-{})", n0(before), n0(now), percent(now, before)));
    }
}

fn percent(low: i64, high: i64) -> String {
    if low <= 0 { "inf".to_string() } else { format!("{:.0}%", (high - low) as f64 * 100.0 / low as f64) }
}

fn write(path: &std::path::Path, rows: &[Row]) {
    let mut sorted: Vec<&Row> = rows.iter().collect();
    sorted.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.variant.cmp(&b.variant)));
    let mut text = String::from("level;variant;status;length;expanded;stored\n");
    for r in sorted {
        text.push_str(&format!("{};{};{};{};{};{}\n", r.level, r.variant, r.status, r.length, r.expanded, r.stored));
    }

    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &std::path::Path) -> Vec<Row> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .skip(1)
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.is_empty())
        .map(|l| {
            let p: Vec<&str> = l.split(';').collect();
            Row {
                level: p[0].to_string(),
                variant: p[1].to_string(),
                status: p[2].to_string(),
                length: p[3].parse().unwrap(),
                expanded: p[4].parse().unwrap(),
                stored: p[5].parse().unwrap(),
            }
        })
        .collect()
}
