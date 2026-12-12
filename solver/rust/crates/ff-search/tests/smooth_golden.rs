//! Golden test of SolutionTrace, SolutionDiff and SolutionSmoother (phase
//! 3-ii), against `tests-data/golden/smooth.txt` (initially the C# solver's
//! dump, byte-identical at the `rust-parity` tag). For every level with a
//! solution in legacy/solution it records the FNV-1a checksum of the
//! twin-canonical trace keys of the best solution (and of the archive's
//! original where legacy/solution/old holds one), the diff sites between the
//! two, and the smoother's result (the exact move string and every count):
//! best against the original, best alone, and where an original exists, the
//! original alone and the original against the best. Smoothed solutions get
//! committed to legacy/solution, so the move strings must not change by
//! accident.
//!
//! The file depends on legacy/solution: after promoting a new solution,
//! regenerate it. `UPDATE_BASELINE=1` rewrites it from Rust's output:
//! `cargo test --release -p ff-search --test smooth_golden`.

use std::fmt::Write as _;
use std::sync::Arc;

use ff_physics::Corpus;
use ff_search::solution_diff::SolutionDiff;
use ff_search::solution_smoother::SolutionSmoother;
use ff_search::solution_trace::{SolutionTrace, TraceKey};
use ff_testkit::golden::BlockFile;
use ff_testkit::{Trial, case, corpus, run};

fn main() {
    let c = corpus();
    let mut names: Vec<String> =
        c.level_names().unwrap().iter().filter(|n| c.try_read_solution(n).is_some()).cloned().collect();
    names.sort();

    let golden =
        Arc::new(BlockFile::load("smooth.txt", names.clone(), |line| line.strip_prefix("level ").map(str::to_string)));
    let mut trials: Vec<Trial> = Vec::new();
    let g = Arc::clone(&golden);
    trials.push(case("SmoothGolden::covers_every_level", move || g.check_keys()));
    for name in names {
        let golden = Arc::clone(&golden);
        trials.push(case(format!("SmoothGolden::matches::{name}"), move || golden.check(&name, &dump(&name))));
    }

    run(trials);
}

/// This level's block of the golden file (the format of the C# console that wrote the first one).
fn dump(name: &str) -> String {
    let c = corpus();
    let level = Arc::new(c.load_level(name).unwrap());
    let best = c.try_read_solution(name).unwrap();
    let orig = c.try_read_original_solution(name).unwrap();
    let has_old = c.solutions_dir().join(Corpus::ORIGINAL_SOLUTIONS_FOLDER).join(format!("{name}.lua")).is_file();

    let mut out = String::new();
    writeln!(out, "level {name}").unwrap();
    let mut trace = SolutionTrace::new(&level).unwrap();
    let best_keys = trace.trace(&best).unwrap();
    writeln!(out, "trace best {} {}", best_keys.len(), fnv(&best_keys)).unwrap();
    let orig_keys = trace.trace(&orig).unwrap();
    if has_old {
        writeln!(out, "trace orig {} {}", orig_keys.len(), fnv(&orig_keys)).unwrap();
    }

    for s in SolutionDiff::diff(&level, &best, &orig).unwrap() {
        writeln!(out, "diff {} {} {} {} {}", s.start, s.end, s.ref_start, s.ref_end, u8::from(s.closed)).unwrap();
    }

    let sites: Vec<String> =
        SolutionDiff::sites(&level, &best, &orig).unwrap().iter().map(|(s, e)| format!("{s}-{e}")).collect();
    writeln!(out, "sites {}", sites.join(",")).unwrap();

    let mut smoother = SolutionSmoother::new(&level).unwrap();
    let mut smooth = |tag: &str, input: &str, reference: Option<&str>| {
        let r = smoother.smooth(input, reference).unwrap();
        writeln!(
            out,
            "smooth {tag} {} {} {} {} {} {} {} {} {} {}",
            r.moves,
            r.input_length,
            r.switches_before,
            r.switches_after,
            r.reference_moves_before,
            r.reference_moves_after,
            r.shared_states_before,
            r.shared_states_after,
            r.accepted,
            u8::from(r.changed)
        )
        .unwrap();
    };
    smooth("ref", &best, Some(&orig));
    smooth("none", &best, None);
    if has_old {
        smooth("orig-none", &orig, None);
        smooth("orig-best", &orig, Some(&best));
    }

    out
}

/// FNV-1a 64 over the bytes of every key in order (C#: the Latin-1 chars).
fn fnv(keys: &[TraceKey]) -> String {
    let mut h: u64 = 14695981039346656037;
    for k in keys {
        for &b in k.iter() {
            h = (h ^ u64::from(b)).wrapping_mul(1099511628211);
        }
    }

    format!("{h:016x}")
}
