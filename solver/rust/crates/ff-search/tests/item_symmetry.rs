//! Port of `Micro/ItemSymmetryTests.cs`: merging identical items (docs/022).
//! Soundness is `MicroTests::Symmetry_IdenticalItemsAreInterchangeable` and
//! the fuzzer; these pin which items count as identical and what merging buys.

mod common;

use std::sync::Arc;

use ff_search::item_symmetry::ItemSymmetry;
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{SolveOptions, Solver};
use ff_testkit::{case, run};

const CLASS: &str = "ItemSymmetryTests";

fn main() {
    run(vec![
        case(format!("{CLASS}::Classes_Gems"), classes_gems),
        case(format!("{CLASS}::Classes_GoalItemsStayApart"), goal_items_stay_apart),
        case(format!("{CLASS}::Merge_Gems_StoresFarFewerStates"), merge_gems),
    ]);
}

/// gems: 88 gems of one kind and shape form one class.
fn classes_gems() {
    let level = common::load("gems");
    let classes = ItemSymmetry::classes(&level, &LevelReduction::compute(&level).unwrap().mobile_models);
    assert_eq!(1, classes.len());
    assert_eq!(88, classes[0].len());
}

/// Items differing in anything the physics reads - here a goal - are never merged.
fn goal_items_stay_apart() {
    let level = Arc::new(ff_testkit::micro_level("goal-out-push-right").build());
    assert!(ItemSymmetry::classes(&level, &LevelReduction::compute(&level).unwrap().mobile_models).is_empty());
}

/// gems: in the same number of expansions, merging stores under three
/// quarters of the states, and the bound reached is at least as high.
fn merge_gems() {
    let level = common::load("gems");
    let options = SolveOptions { max_nodes: 100_000, threads: 6, ..SolveOptions::default() };
    let merged = Solver::new(&level, None).unwrap().solve(&options);
    let apart =
        Solver::new(&level, None).unwrap().solve(&SolveOptions { merge_identical_items: false, ..options.clone() });

    assert!(
        merged.states_stored < apart.states_stored * 3 / 4,
        "stored {} -> {}",
        apart.states_stored,
        merged.states_stored
    );
    assert!(merged.deepest_f >= apart.deepest_f, "bound {} -> {}", apart.deepest_f, merged.deepest_f);
}
