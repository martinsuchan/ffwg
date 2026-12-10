//! Helpers shared by the ported search test files: the in-scope part of
//! `Micro/MicroVariants.cs` (every A* configuration the micro suite runs, with
//! a shared result cache), `TestCorpus.cs`'s level and solution access, and
//! `MicroBaselineTests.StatusOf`. Each test binary uses a subset, hence the
//! `dead_code` allow.
//!
//! The macro / items / layouts columns of the C# matrix are not ported (the
//! experimental solvers stay C#-only).

#![allow(dead_code)]

pub mod micro_checks;
pub mod micro_fuzzer;
pub mod reference_bfs;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ff_physics::Level;
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{PartialOrderMode, SolveOptions, SolveResult, Solver};
use ff_testkit::MicroLevel;

/// C# `TestCorpus.Instance.LoadLevel(name)`.
pub fn load(name: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(name).unwrap_or_else(|e| panic!("{name}: {e}")))
}

/// C# `TestCorpus.Solution(name)`: the level's recorded solution.
pub fn solution(name: &str) -> String {
    ff_testkit::corpus().try_read_solution(name).unwrap_or_else(|| panic!("no reference solution for {name}"))
}

/// A solver with the CLI's reduction (`LevelReduction::verified` against the
/// recorded solution), as `ffsolve solve` builds it.
pub fn verified_solver(name: &str) -> (Arc<Level>, Solver) {
    let level = load(name);
    let reduction = LevelReduction::verified(&level, Some(&solution(name))).unwrap();
    let solver = Solver::new(&level, Some(reduction)).unwrap();
    (level, solver)
}

/// What a solver variant promises, and therefore what the matrix holds it to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Promise {
    /// Claims the shortest solution: must return exactly the optimum, flagged optimal.
    Optimal,
    /// Weighted A*: a valid solution no longer than weight x optimum.
    Bounded,
    /// Knowingly incomplete or inadmissible: any valid solution.
    Valid,
}

/// C# `MicroVariant` (the in-scope ones).
pub struct MicroVariant {
    pub id: &'static str,
    pub promise: Promise,
    pub weight: f64,
    pub run: fn(&Arc<Level>) -> SolveResult,
    pub known_bug: Option<&'static str>,
}

/// Expansions, not time, bound every micro run (deterministic counts).
pub const NODE_LIMIT: i64 = 300_000;

fn options(weight: f64) -> SolveOptions {
    SolveOptions { weight, max_nodes: NODE_LIMIT, time_limit: Some(Duration::from_secs(60)), ..SolveOptions::default() }
}

fn solve(level: &Arc<Level>, reduction: Option<LevelReduction>, options: SolveOptions) -> SolveResult {
    Solver::new(level, reduction).unwrap().solve(&options)
}

/// The in-scope variants, in the C# order.
pub fn variants() -> &'static [MicroVariant] {
    static ALL: OnceLock<Vec<MicroVariant>> = OnceLock::new();
    ALL.get_or_init(|| {
        let v = |id, promise, weight, run| MicroVariant { id, promise, weight, run, known_bug: None };
        vec![
            v("astar", Promise::Optimal, 1.0, |l| solve(l, None, options(1.0))),
            v("astar-safe", Promise::Optimal, 1.0, |l| solve(l, Some(LevelReduction::safe(l).unwrap()), options(1.0))),
            v("astar-nostuck", Promise::Optimal, 1.0, |l| {
                solve(l, None, SolveOptions { detect_stuck: false, ..options(1.0) })
            }),
            v("astar-nodist", Promise::Optimal, 1.0, |l| {
                solve(l, None, SolveOptions { stuck_distances: false, ..options(1.0) })
            }),
            v("astar-nomerge", Promise::Optimal, 1.0, |l| {
                solve(l, None, SolveOptions { merge_identical_items: false, ..options(1.0) })
            }),
            v("astar-sleep", Promise::Optimal, 1.0, |l| {
                solve(l, None, SolveOptions { partial_order: PartialOrderMode::SleepSets, ..options(1.0) })
            }),
            v("astar-pairwise", Promise::Optimal, 1.0, |l| {
                solve(l, None, SolveOptions { partial_order: PartialOrderMode::Pairwise, ..options(1.0) })
            }),
            v("wastar-2", Promise::Bounded, 2.0, |l| solve(l, None, options(2.0))),
            v("work-3", Promise::Valid, 1.0, |l| solve(l, None, SolveOptions { work_penalty: 3, ..options(1.0) })),
        ]
    })
}

pub fn variant(id: &str) -> &'static MicroVariant {
    variants().iter().find(|v| v.id == id).unwrap_or_else(|| panic!("no variant '{id}'"))
}

/// The finding that breaks this (level, variant) cell, or `None`.
pub fn known_bug(level: &MicroLevel, variant: &MicroVariant) -> Option<String> {
    level.known_bug(&format!("matrix:{}", variant.id)).map(str::to_string).or(variant.known_bug.map(str::to_string))
}

/// A known-bug id ending in '!' marks a cell that is not safe to run at all.
pub fn is_hazard(known_bug: Option<&str>) -> bool {
    known_bug.is_some_and(|k| k.ends_with('!'))
}

type Cell = Arc<OnceLock<SolveResult>>;

/// C# `MicroVariants.Result`: one run per (level, variant) per test binary.
pub fn result(level: &MicroLevel, variant: &MicroVariant) -> SolveResult {
    static CACHE: OnceLock<Mutex<HashMap<(String, &'static str), Cell>>> = OnceLock::new();
    let cell = {
        let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(cache.entry((level.name.clone(), variant.id)).or_default())
    };

    cell.get_or_init(|| (variant.run)(&Arc::new(level.build()))).clone()
}

/// C# `MicroBaselineTests.StatusOf`: the status without the variable parts.
pub fn status_of(r: &SolveResult) -> &'static str {
    if r.solved() {
        "solved"
    } else if r.status.contains("limit") {
        "limit"
    } else if r.status.starts_with("unsolvable") {
        "unsolvable"
    } else {
        "exhausted"
    }
}

/// C# `{n:N0}` (invariant culture: `,` thousands separators).
pub fn n0(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }

        out.push(c);
    }

    if n < 0 { format!("-{out}") } else { out }
}

/// C# `MicroCorpus.None`: the sentinel row standing in for an empty set.
pub const NONE: &str = "(none)";

/// C# `MicroCorpus.Rows(check, knownBug, applies)`: the micro levels that run
/// `check` normally, or (`known_bug`) the ones it is known to fail on; the
/// [`NONE`] row stands in for an empty set.
pub fn micro_rows(check: &str, known_bug: bool, applies: Option<fn(&MicroLevel) -> bool>) -> Vec<String> {
    let rows: Vec<String> = ff_testkit::micro_levels()
        .iter()
        .filter(|l| applies.is_none_or(|a| a(l)))
        .filter(|l| l.known_bug(check).is_some() == known_bug)
        .map(|l| l.name.clone())
        .collect();
    if rows.is_empty() { vec![NONE.to_string()] } else { rows }
}

/// C# `MicroVariants.Rows(knownBug)`: matrix rows (level, variant) for the
/// normal run, or the known-bug ones; `(NONE, NONE)` for an empty set.
pub fn matrix_rows(known_bug_rows: bool) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for level in ff_testkit::micro_levels() {
        for variant in variants() {
            if known_bug(level, variant).is_some() == known_bug_rows {
                rows.push((level.name.clone(), variant.id.to_string()));
            }
        }
    }

    if rows.is_empty() { vec![(NONE.to_string(), NONE.to_string())] } else { rows }
}
