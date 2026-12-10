//! Port of `Micro/MicroTests.cs`: the micro-level regression suite -
//! hand-drawn rooms (`Micro/Levels/*.lvl`), each judged against an
//! independent full-state BFS (`common::reference_bfs`). The rules live in
//! `common::micro_checks`, shared with the fuzzer.
//!
//! Every check exists twice: over the levels it should pass, and as
//! `KnownBug` (ignored) trials over the levels a file marks as broken by a
//! known finding (`cargo test -- --ignored`). When those go green, delete the
//! level's `known-bug` entry.
//!
//! Not ported: `ExactRouter_AgreesWithTheEngine` and
//! `Footprint_OtherFishOutsideItDoesNotMatter` (InertRouter / LayoutFootprint,
//! experimental solvers that stay C#-only), and the matrix columns
//! macro / items / layouts.
//!
//! `Window_RemovesTheDetour` (the levels with a `detour`) and its `_KnownBug`
//! twin run the WindowOptimizer (phase 3).

mod common;

use std::sync::Arc;

use common::micro_checks::{self, Violation};
use common::reference_bfs::{self, StateGraph};
use common::{NONE, n0};
use ff_physics::{Room, SolutionValidator};
use ff_search::window_optimizer::WindowOptimizer;
use ff_testkit::{Completion, Trial, case, ignorable, inconclusive, known_bug, run};

const CLASS: &str = "MicroTests";

type Check = fn(&StateGraph) -> Vec<Violation>;

fn main() {
    let mut trials: Vec<Trial> = Vec::new();

    // ---------------------------------------------------------------- oracle --
    for level in ff_testkit::micro_levels() {
        let name = level.name.clone();
        trials.push(case(format!("{CLASS}::Oracle_ConfirmsExpectedOptimum::{name}"), move || oracle(&name)));
    }

    // ---------------------------------------------------------------- matrix --
    for known in [false, true] {
        let method = if known { "Matrix_KnownBug" } else { "Matrix" };
        for (level, variant) in common::matrix_rows(known) {
            let t = ignorable(format!("{CLASS}::{method}::{level},{variant}"), move || check_matrix(&level, &variant));
            trials.push(if known { known_bug(t) } else { t });
        }
    }

    // ------------------------------------------------------- state properties --
    let properties: [(&str, &str, &str, Check); 6] = [
        ("Heuristic_IsAdmissible", "admissible", "overestimates", micro_checks::admissible),
        ("Heuristic_IsConsistent", "consistent", "inconsistent edges", micro_checks::consistent),
        ("Reduction_FrozenModelsNeverMove", "reduction", "frozen-model moves", micro_checks::reduction),
        ("Symmetry_IdenticalItemsAreInterchangeable", "symmetry", "asymmetric outcomes", micro_checks::symmetry_sound),
        ("StuckEstimate_IsAdmissible", "stuck-estimate", "overestimates", micro_checks::stuck_estimate),
        ("Stuck_NeverCondemnsASolvableState", "stuck", "solvable states condemned", micro_checks::stuck),
    ];
    for (method, check_id, what, check) in properties {
        for known in [false, true] {
            for level in common::micro_rows(check_id, known, None) {
                let name = if known {
                    format!("{CLASS}::{method}_KnownBug::{level}")
                } else {
                    format!("{CLASS}::{method}::{level}")
                };
                let t = case(name, move || check_property(&level, what, check));
                trials.push(if known { known_bug(t) } else { t });
            }
        }
    }

    // ---------------------------------------------------------------- window --
    for known in [false, true] {
        for level in common::micro_rows("window", known, Some(|l| l.detour.is_some())) {
            let name = if known {
                format!("{CLASS}::Window_RemovesTheDetour_KnownBug::{level}")
            } else {
                format!("{CLASS}::Window_RemovesTheDetour::{level}")
            };
            let t = case(name, move || check_window(&level));
            trials.push(if known { known_bug(t) } else { t });
        }
    }

    run(trials);
}

/// The window optimiser turns the level's deliberately long `detour` solution into an optimal one.
fn check_window(name: &str) {
    if name == NONE {
        return;
    }

    let micro = ff_testkit::micro_level(name);
    let level = Arc::new(micro.build());
    let detour = micro.detour.as_deref().unwrap();
    let solves = |moves: &str| SolutionValidator::validate(&mut Room::new(level.clone()).unwrap(), moves).solved;
    assert!(solves(detour), "{name}: the detour in the file is not a solution");

    let result = WindowOptimizer::new(level.clone(), None).optimize_with(detour, 16, 1, 2_000_000, None).unwrap();
    assert!(solves(&result.moves), "{name}: optimised solution does not replay");
    assert_eq!(
        micro.expect,
        Some(result.moves.len() as i32),
        "{name}: {} -> {} ({}), optimum {}",
        detour.len(),
        result.moves,
        result.moves.len(),
        show(micro.expect)
    );
}

/// The level file's own claim: its hand-written optimum is what the oracle finds.
fn oracle(name: &str) {
    let micro = ff_testkit::micro_level(name);
    let graph = reference_bfs::for_level(micro);

    assert_eq!(
        micro.expect,
        graph.optimum(),
        "{name}: the file says {}, the oracle finds {} over {} states (one optimum: {})",
        show(micro.expect),
        show(graph.optimum()),
        n0(graph.count() as i64),
        graph.optimal_moves().unwrap_or_else(|| "-".to_string())
    );

    if let Some(moves) = graph.optimal_moves() {
        let mut room = Room::new(Arc::new(micro.build())).unwrap();
        assert!(SolutionValidator::validate(&mut room, &moves).solved, "{name}: oracle path does not replay");
    }
}

/// Every solver variant on every level, held to what that variant promises.
fn check_matrix(name: &str, variant_id: &str) -> Result<Completion, ff_testkit::Failed> {
    if name == NONE {
        return Ok(Completion::Completed);
    }

    let micro = ff_testkit::micro_level(name);
    let variant = common::variant(variant_id);
    let known = common::known_bug(micro, variant);
    if common::is_hazard(known.as_deref()) {
        return inconclusive(format!(
            "{name} / {variant_id}: not run - known bug {} hangs or exhausts memory here",
            known.unwrap()
        ));
    }

    let level = Arc::new(micro.build());
    let failure = micro_checks::matrix(
        &level,
        reference_bfs::for_level(micro).optimum(),
        variant,
        &common::result(micro, variant),
        true,
    );
    match failure {
        None => Ok(Completion::Completed),
        Some(f) => Err(format!("{name} / {f}").into()),
    }
}

fn check_property(name: &str, what: &str, check: Check) {
    if name == NONE {
        return;
    }

    let violations = check(&reference_bfs::for_level(ff_testkit::micro_level(name)));
    assert!(
        violations.is_empty(),
        "{name}: {} {what}, e.g.\n  {}",
        violations.len(),
        violations
            .iter()
            .take(5)
            .map(|v| format!("{}{}", v.message, v.cause.as_ref().map_or(String::new(), |c| format!("  [{c}]"))))
            .collect::<Vec<_>>()
            .join("\n  ")
    );
}

fn show(value: Option<i32>) -> String {
    value.map_or_else(|| "unsolvable".to_string(), |v| v.to_string())
}
