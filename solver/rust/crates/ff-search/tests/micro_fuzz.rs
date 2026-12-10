//! Port of `Micro/MicroFuzzTests.cs`: differential fuzzing against the oracle
//! (`common::micro_fuzzer`).
//!
//! **Smoke** runs in the default suite: fixed seeds (the C# ones, so the same
//! 2 x 400 candidate rooms) - deterministic, seconds. It fails on any
//! violation not attributed to an open finding and prints how many each open
//! finding accounted for.
//!
//! **Deep** is on demand, for hunting (inconclusive without `FUZZ_COUNT`):
//!
//! ```text
//! $env:FUZZ_COUNT=5000; $env:FUZZ_SEED=7; cargo test --release -p ff-search --test micro_fuzz -- Fuzz_Deep
//! ```
//!
//! Each new kind of failure is minimised and written as a ready-to-commit
//! `.lvl` file under `%TEMP%\ffwg-fuzz\`, and printed.

mod common;

use std::fmt::Write as _;

use common::micro_fuzzer::{self, Case, Finding};
use common::n0;
use ff_testkit::{Completion, case, ignorable, inconclusive, run};

const CLASS: &str = "MicroFuzzTests";

const SMOKE_SEED: u64 = 20261113;

const SMOKE_CANDIDATES: i32 = 400;

const STATE_CAP: usize = 40_000;

fn main() {
    run(vec![
        case(format!("{CLASS}::Fuzz_Smoke_NoUnexplainedFailures"), || {
            fuzz(SMOKE_SEED, 0, SMOKE_CANDIDATES, false, false)
        }),
        // Rooms whose plain items are all identical, for merging them (docs/022).
        case(format!("{CLASS}::Fuzz_Smoke_IdenticalItems"), || fuzz(SMOKE_SEED + 1, 0, SMOKE_CANDIDATES, false, true)),
        ignorable(format!("{CLASS}::Fuzz_Deep"), fuzz_deep),
    ]);
}

fn fuzz_deep() -> Result<Completion, ff_testkit::Failed> {
    let Ok(count_text) = std::env::var("FUZZ_COUNT") else {
        return inconclusive("set FUZZ_COUNT (and optionally FUZZ_SEED, FUZZ_START) to run the deep fuzz");
    };

    let seed: u64 = std::env::var("FUZZ_SEED").unwrap_or_else(|_| "1".to_string()).parse().unwrap();
    let start: i32 = std::env::var("FUZZ_START").unwrap_or_else(|_| "0".to_string()).parse().unwrap();
    let identical = std::env::var("FUZZ_IDENTICAL").as_deref() == Ok("1");
    fuzz(seed, start, count_text.parse().unwrap(), true, identical);
    Ok(Completion::Completed)
}

fn fuzz(seed: u64, start: i32, count: i32, minimize: bool, identical: bool) {
    let cases = micro_fuzzer::run(seed, start, count, STATE_CAP, identical);

    let solvable: Vec<i32> = cases.iter().filter_map(|c| c.optimum).collect();
    let range = match (solvable.iter().min(), cases.iter().filter_map(|c| c.optimum).max()) {
        (Some(lo), Some(hi)) => format!("{lo}-{hi}"),
        _ => "-".to_string(),
    };
    println!(
        "seed {seed}: {} usable rooms of {count} candidates ({} solvable, optimum {range}, up to {} states)",
        cases.len(),
        solvable.len(),
        n0(cases.iter().map(|c| c.states).max().unwrap_or(0) as i64)
    );

    let all: Vec<(&Case, &Finding)> = cases.iter().flat_map(|c| c.findings.iter().map(move |f| (c, f))).collect();

    // Known (attributed) findings, grouped and counted.
    let mut known: Vec<(String, usize)> = Vec::new();
    for (_, f) in all.iter().filter(|(_, f)| f.cause.is_some()) {
        let key = format!("{:<6} {}", f.cause.as_deref().unwrap(), f.check);
        match known.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += 1,
            None => known.push((key, 1)),
        }
    }

    known.sort_by(|a, b| a.0.cmp(&b.0));
    for (key, n) in &known {
        println!("  known  {key}: {n} rooms");
    }

    let unexplained: Vec<&(&Case, &Finding)> = all.iter().filter(|(_, f)| f.cause.is_none()).collect();
    if unexplained.is_empty() {
        return;
    }

    let mut report = format!("{} unexplained failures (seed {seed}):\n", unexplained.len());
    let mut groups: Vec<(&str, Vec<&(&Case, &Finding)>)> = Vec::new();
    for x in &unexplained {
        match groups.iter_mut().find(|(check, _)| *check == x.1.check) {
            Some((_, list)) => list.push(x),
            None => groups.push((x.1.check.as_str(), vec![x])),
        }
    }

    for (check, group) in groups {
        // C# OrderBy(States).First(): the first of the smallest (stable).
        let &&(first, finding) = group.iter().min_by_key(|x| x.0.states).unwrap();
        let _ = write!(
            report,
            "\n== {check}: {} rooms; smallest is #{} ({} states)\n   {}\n",
            group.len(),
            first.index,
            first.states,
            finding.message
        );

        let mut room = first.room.clone();
        if minimize {
            room = micro_fuzzer::minimize(
                room,
                |candidate| {
                    micro_fuzzer::evaluate(first.index, candidate, STATE_CAP, true)
                        .is_some_and(|c| c.findings.iter().any(|f| f.check == check && f.cause.is_none()))
                },
                120,
            );
        }

        let shrunk = micro_fuzzer::evaluate(first.index, &room, STATE_CAP, true);
        let optimum = shrunk.as_ref().and_then(|s| s.optimum).map_or_else(|| "none".to_string(), |o| o.to_string());
        let message = shrunk
            .as_ref()
            .and_then(|s| s.findings.iter().find(|f| f.check == check))
            .map_or(finding.message.clone(), |f| f.message.clone());
        let lvl = room.to_lvl(Some(&format!(
            "# expect: {optimum}\n# tags:   fuzz\n# why:    found by the fuzzer (seed {seed}, room #{}): {check}\n#         {message}\n",
            first.index
        )));
        report.push_str(&lvl);

        if minimize {
            let dir = std::env::temp_dir().join("ffwg-fuzz");
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("fuzz-{seed}-{}-{}.lvl", first.index, check.replace(':', "-")));
            std::fs::write(&path, &lvl).unwrap();
            let _ = writeln!(report, "   written to {}", path.display());
        }
    }

    panic!("{report}");
}
