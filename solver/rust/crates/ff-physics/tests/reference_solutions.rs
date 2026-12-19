//! Port of `ReferenceSolutionTests.cs`: the port's primary correctness
//! argument. Every solution the game itself recorded (legacy/solution/*.lua)
//! must drive this engine to Solved - one case per level, so a failure names
//! the level that broke. The replaced originals in old/ must still solve and be
//! longer than what replaced them.

use std::sync::Arc;

use ff_physics::{Corpus, Room, SolutionValidator};
use ff_testkit::{Trial, case, run};

const CLASS: &str = "ReferenceSolutionTests";

fn main() {
    let corpus = ff_testkit::corpus();
    let mut trials: Vec<Trial> = Vec::new();

    for level in corpus.levels_with_solutions().unwrap() {
        trials.push(case(format!("{CLASS}::ReferenceSolution_ReachesSolved::{level}"), move || {
            let corpus = ff_testkit::corpus();
            let moves = corpus.try_read_solution(&level).unwrap_or_else(|| panic!("no solution for {level}"));
            let mut room = Room::new(Arc::new(corpus.load_level(&level).unwrap())).unwrap();
            let result = SolutionValidator::validate(&mut room, &moves);

            assert!(result.error.is_none(), "{level}: {}", result.error.unwrap_or_default());
            assert_eq!(moves.chars().count() as i32, result.steps, "{level}: not every move applied");
            assert!(result.solved, "{level}: all {} moves applied but the room is not solved", moves.len());
        }));
    }

    for level in replaced_levels(corpus) {
        trials.push(case(
            format!("{CLASS}::ReplacedOriginal_StillSolves_AndIsLongerThanItsReplacement::{level}"),
            move || {
                let corpus = ff_testkit::corpus();
                let original =
                    corpus.try_read_original_solution(&level).unwrap_or_else(|| panic!("no original for {level}"));
                let best = corpus
                    .try_read_solution(&level)
                    .unwrap_or_else(|| panic!("{level}: an original in old/ but no solution replacing it"));

                let mut room = Room::new(Arc::new(corpus.load_level(&level).unwrap())).unwrap();
                let result = SolutionValidator::validate(&mut room, &original);
                assert!(result.error.is_none(), "{level}: {}", result.error.unwrap_or_default());
                assert!(result.solved, "{level}: the original no longer reaches Solved");
                assert!(best.len() < original.len(), "{level}: the replacement is not shorter than the original");
            },
        ));
    }

    // Guards the cases above against passing vacuously: a missing or truncated
    // solver/levels export would otherwise silently reduce them to zero.
    trials.push(case(format!("{CLASS}::Corpus_CoversEveryLevelThatHasASolution"), || {
        let count = ff_testkit::corpus().levels_with_solutions().unwrap().len();
        assert_eq!(
            82, count,
            "expected 82 levels with both geometry and a solution, found {count}. If level content changed, \
             re-run scripts\\export-levels.ps1 and update this number."
        );
    }));

    run(trials);
}

/// The archive's solutions that a shorter one replaced (legacy/solution/old/*.lua), ordinal order.
fn replaced_levels(corpus: &Corpus) -> Vec<String> {
    let dir = corpus.solutions_dir().join(Corpus::ORIGINAL_SOLUTIONS_FOLDER);
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "lua"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}
