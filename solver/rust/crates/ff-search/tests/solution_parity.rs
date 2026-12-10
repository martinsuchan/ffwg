//! Parity of SolutionTrace, SolutionDiff and SolutionSmoother with the C# solver
//! (phase 3-ii). Not a C# test file: the C# side is a scratch console that writes
//! the same dump. For every level with a solution in legacy/solution it records the
//! FNV-1a checksum of the twin-canonical trace keys of the best solution (and of
//! the archive's original where legacy/solution/old holds one), the diff sites
//! between the two, and the smoother's result (the exact move string and every
//! count): best against the original, best alone, and where an original exists,
//! the original alone and the original against the best. Smoothed solutions get
//! committed to legacy/solution, so the move strings must match byte for byte.
//!
//! `FF_SMOOTH_CS` names the C# dump; without it every case is inconclusive
//! (ignored). `FF_SMOOTH_RS` additionally writes the Rust dump to that file.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use ff_physics::Corpus;
use ff_search::solution_diff::SolutionDiff;
use ff_search::solution_smoother::SolutionSmoother;
use ff_search::solution_trace::{SolutionTrace, TraceKey};
use ff_testkit::{Completion, Trial, corpus, ignorable, inconclusive, run};

fn main() {
    let c = corpus();
    let mut names: Vec<String> =
        c.level_names().unwrap().iter().filter(|n| c.try_read_solution(n).is_some()).cloned().collect();
    names.sort();

    let mut trials: Vec<Trial> = Vec::new();
    for name in names {
        trials.push(ignorable(format!("SolutionParity::matches_csharp::{name}"), move || {
            let Some(expected) = csharp_blocks() else {
                return inconclusive("set FF_SMOOTH_CS to the C# smoothing dump to compare");
            };

            let actual = dump(&name);
            if std::env::var("FF_SMOOTH_RS").is_ok() {
                rust_blocks().lock().unwrap().insert(name.clone(), actual.clone());
                write_rust_dump();
            }

            let expected = expected.get(&name).unwrap_or_else(|| panic!("{name}: not in the C# dump"));
            for (a, e) in actual.lines().zip(expected.lines()) {
                assert_eq!(a, e, "{name}: first differing line");
            }
            assert_eq!(actual.lines().count(), expected.lines().count(), "{name}: line count");
            Ok(Completion::Completed)
        }));
    }

    run(trials);
}

/// This level's block of the dump, in the C# console's format.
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

/// The C# dump split into one block per level (`level <name>` line first).
fn csharp_blocks() -> Option<&'static HashMap<String, String>> {
    static BLOCKS: OnceLock<Option<HashMap<String, String>>> = OnceLock::new();
    BLOCKS
        .get_or_init(|| {
            let path = std::env::var("FF_SMOOTH_CS").ok()?;
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")).replace("\r\n", "\n");
            let mut blocks = HashMap::new();
            for block in text.split("level ").skip(1) {
                let name = block.lines().next().unwrap().to_string();
                blocks.insert(name, format!("level {block}"));
            }
            Some(blocks)
        })
        .as_ref()
}

fn rust_blocks() -> &'static Mutex<HashMap<String, String>> {
    static BLOCKS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    BLOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Rewrites the whole Rust dump (levels in ordinal order) after each level.
fn write_rust_dump() {
    let Ok(path) = std::env::var("FF_SMOOTH_RS") else {
        return;
    };
    let blocks = rust_blocks().lock().unwrap();
    let mut names: Vec<&String> = blocks.keys().collect();
    names.sort();
    let text: String = names.into_iter().map(|n| blocks[n].as_str()).collect();
    std::fs::write(&path, text).unwrap();
}
