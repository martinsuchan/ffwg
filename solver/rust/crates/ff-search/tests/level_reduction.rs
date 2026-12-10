//! Port of `LevelReductionTests.cs`. The level reduction claims certain models
//! can never move, and the search then leaves them out of its state key. If
//! that claim is wrong the search can prune a path it needed, so the claim is
//! checked against the strongest evidence available: the recorded solutions.

use std::sync::Arc;

use ff_physics::{Level, Room};
use ff_search::level_reduction::LevelReduction;
use ff_testkit::{Trial, case, run};

const CLASS: &str = "LevelReductionTests";

/// C# `TestCorpus.Solution`: the archive's solution (old/ where replaced).
fn solution(level: &str) -> String {
    ff_testkit::corpus()
        .try_read_original_solution(level)
        .unwrap_or_else(|| panic!("no reference solution for {level}"))
}

fn load(level: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(level).unwrap())
}

fn main() {
    let corpus = ff_testkit::corpus();
    let levels = corpus.levels_with_solutions().unwrap();
    let mut trials: Vec<Trial> = Vec::new();

    // The soundness test: every model the analysis freezes must still be exactly
    // where the opening settle put it after every move of the recorded solution.
    for name in &levels {
        let name = name.clone();
        trials.push(case(format!("{CLASS}::FrozenModelsNeverMoveDuringReferenceSolutions::{name}"), move || {
            let level = load(&name);
            let moves = solution(&name);
            let reduction = LevelReduction::verified(&level, Some(&moves)).unwrap();
            replay_keeps_still(&level, &moves, &reduction.frozen_models, &name);
        }));
    }

    // The analysis has to stand on its own, without the Verified safety net.
    for name in &levels {
        let name = name.clone();
        trials.push(case(format!("{CLASS}::UnverifiedAnalysisAgreesWithEveryReferenceSolution::{name}"), move || {
            let level = load(&name);
            let moves = solution(&name);
            let frozen = LevelReduction::compute(&level).unwrap().frozen_models;
            replay_keeps_still(&level, &moves, &frozen, &name);
        }));
    }

    trials.push(case(format!("{CLASS}::FreezesAMeaningfulShareOfTheCorpus"), || {
        let (mut mutable, mut mobile, mut levels_reduced) = (0usize, 0usize, 0usize);
        for name in ff_testkit::corpus().levels_with_solutions().unwrap() {
            let level = load(&name);
            let reduction = LevelReduction::verified(&level, Some(&solution(&name))).unwrap();
            mutable += level.mutable_models.len();
            mobile += reduction.mobile_models.len();
            if !reduction.frozen_models.is_empty() {
                levels_reduced += 1;
            }
        }

        assert!(mutable - mobile > 50, "expected real reduction, got {mobile}/{mutable} mobile");
        assert!(levels_reduced > 5, "only {levels_reduced} level(s) reduced at all");
    }));

    trials.push(case(format!("{CLASS}::StateKeyCoversExactlyTheMobileModels"), || {
        let level = load("library");
        let reduction = LevelReduction::verified(&level, Some(&solution("library"))).unwrap();
        assert_eq!(reduction.mobile_models.len() * 5, reduction.state_key_size());
        assert_eq!(
            level.mutable_models.len(),
            reduction.mobile_models.len() + reduction.frozen_models.len(),
            "every type-mutable model should be classified either mobile or frozen"
        );
    }));

    // Rust-only: the Verified fallback and the frozen-moved guard, which no
    // corpus level exercises (the analysis is never contradicted there).
    trials.push(case("LevelReductionRs::VerifiedFallsBackToSafeWhenTheSolutionMovesAFrozenModel", || {
        let (level, moves, moving, still) = moving_and_still_items("library");
        let safe = LevelReduction::safe(&level).unwrap();

        let wrong = LevelReduction::with_frozen(&level, &[moving]).unwrap();
        let checked = LevelReduction::verify_against(&level, wrong, Some(&moves)).unwrap();
        assert_eq!(checked.mobile_models, safe.mobile_models);
        assert!(checked.frozen_models.is_empty());
        assert_eq!(checked.walls, safe.walls);

        // A frozen model the solution leaves alone survives verification.
        let fine = LevelReduction::with_frozen(&level, &[still]).unwrap();
        let checked = LevelReduction::verify_against(&level, fine, Some(&moves)).unwrap();
        assert_eq!(checked.frozen_models, [still]);
        assert!(checked.is_frozen(still) && !checked.is_frozen(moving));

        // No known solution: the analysis is taken as is.
        let wrong = LevelReduction::with_frozen(&level, &[moving]).unwrap();
        assert_eq!(LevelReduction::verify_against(&level, wrong, None).unwrap().frozen_models, [moving]);
    }));

    trials.push(case("LevelReductionRs::ThrowIfFrozenMovedNamesTheModel", || {
        let (level, moves, moving, _) = moving_and_still_items("library");
        let wrong = LevelReduction::with_frozen(&level, &[moving]).unwrap();
        let mut room = Room::new(level.clone()).unwrap();
        assert!(wrong.throw_if_frozen_moved(&room).is_ok());
        let mut error = None;
        for symbol in moves.chars() {
            assert!(room.apply_move(symbol));
            if let Err(e) = wrong.throw_if_frozen_moved(&room) {
                error = Some(e);
                break;
            }
        }

        let error = error.expect("the solution moves the model");
        let prefix = format!("library: model {moving} ({}) was proven immobile", level.models[moving].kind);
        assert!(error.starts_with(&prefix), "{error}");
        assert!(error.ends_with("rerun with the type-level reduction (LevelReduction.Safe)"), "{error}");
    }));

    run(trials);
}

/// A type-mutable non-fish model the level's solution moves, and one it never moves.
fn moving_and_still_items(name: &str) -> (Arc<Level>, String, usize, usize) {
    let level = load(name);
    let moves = solution(name);
    let mut room = Room::new(level.clone()).unwrap();
    let start: Vec<(i16, i16)> = (0..level.model_count()).map(|i| (room.state(i).x, room.state(i).y)).collect();
    let mut moved = vec![false; level.model_count()];
    for symbol in moves.chars() {
        assert!(room.apply_move(symbol));
        for i in 0..level.model_count() {
            moved[i] |= (room.state(i).x, room.state(i).y) != start[i];
        }
    }

    let items: Vec<usize> =
        level.mutable_models.iter().copied().filter(|&m| !level.units.iter().any(|u| u.model == m)).collect();
    let moving = *items.iter().find(|&&m| moved[m]).expect("an item that moves");
    let still = *items.iter().find(|&&m| !moved[m]).expect("an item that never moves");
    (level, moves, moving, still)
}

fn replay_keeps_still(level: &Arc<Level>, moves: &str, frozen: &[usize], name: &str) {
    let mut room = Room::new(level.clone()).unwrap();

    // The baseline is where the opening settle leaves things, not what the level
    // file declares (solver/docs/012).
    let count = level.model_count();
    let start_x: Vec<i16> = (0..count).map(|i| room.state(i).x).collect();
    let start_y: Vec<i16> = (0..count).map(|i| room.state(i).y).collect();

    for (i, symbol) in moves.chars().enumerate() {
        assert!(room.apply_move(symbol), "{name}: move {i} was rejected");
        for &model in frozen {
            let m = room.state(model);
            assert!(
                m.x == start_x[model] && m.y == start_y[model] && !m.is_lost && !m.is_out,
                "{name}: model {model} ({}) was frozen by the analysis but moved from ({},{}) to ({},{}) after move {i}",
                level.models[model].kind,
                start_x[model],
                start_y[model],
                m.x,
                m.y
            );
        }
    }
}
