//! Smoke test of the libtest-mimic harness and the shared helpers: the corpus
//! resolves, the digest CSV reads, and each trial flavour behaves.

use ff_testkit::{
    Completion, CsvTable, case, ignorable, inconclusive, inconclusive_trial, known_bug, known_bug_if, run, trial,
};

fn main() {
    let trials = vec![
        case("Smoke::corpus_resolves", || {
            let corpus = ff_testkit::corpus();
            assert!(corpus.levels_dir().join("index.json").is_file(), "{}", corpus.levels_dir().display());
            assert!(corpus.solutions_dir().is_dir());
            assert!(ff_testkit::repo_root().join("legacy").is_dir());
        }),
        trial("Smoke::digest_csv_reads", || {
            let table =
                CsvTable::read(ff_testkit::micro_dir().join("physics-digest.csv")).map_err(|e| e.to_string())?;
            if table.header != ["level", "steps", "digest"] || table.rows.is_empty() {
                return Err(format!("unexpected digest table: {:?}", table.header).into());
            }

            Ok(())
        }),
        case("Smoke::micro_levels_load", || {
            let levels = ff_testkit::micro_levels();
            assert_eq!(levels.len(), 18);
            assert!(levels.windows(2).all(|w| w[0].name < w[1].name), "name order");
            let unsound = ff_testkit::micro_level("pairwise-unsound");
            assert!(unsound.known_bug("matrix:macro").is_some());
            assert_eq!(unsound.known_bug("matrix"), None, "a check name, not a prefix of one");
            assert_eq!(unsound.known_bug("matrix:astar-pairwise:x"), unsound.known_bug("matrix:astar-pairwise"));
            assert!(levels.iter().any(|l| l.detour.as_deref() == Some("lllul")));
            for level in levels {
                level.build();
            }

            let scenarios = ff_testkit::micro::scenario_levels();
            assert_eq!(scenarios.len(), 12);
            assert!(scenarios.iter().all(|s| s.lesson.is_some() && !s.traps.is_empty()));
            let step = ff_testkit::micro::scenario_level("drop-onto-step");
            assert!(step.traps.iter().all(|(moves, _)| !moves.contains(' ')));
        }),
        case("Smoke::xorshift_and_fnv", || {
            // The C# generator: state = (seed * golden) | 1, xorshift 13/7/17.
            let mut rng = ff_testkit::XorShift::new(0);
            assert_eq!(
                rng.next_u64(),
                (1u64 ^ (1 << 13)) ^ ((1u64 ^ (1 << 13)) >> 7) ^ {
                    let s = (1u64 ^ (1 << 13)) ^ ((1u64 ^ (1 << 13)) >> 7);
                    s << 17
                }
            );
            assert_eq!(ff_testkit::fnv1a_utf16(""), 1_469_598_103_934_665_603);
            let mut r = ff_testkit::XorShift::new(42);
            assert!((0..1000).all(|_| (3..7).contains(&r.next(3, 7))));
        }),
        ignorable("Smoke::runtime_completion", || Ok(Completion::Completed)),
        ignorable("Smoke::runtime_inconclusive", || inconclusive("decided at run time")),
        inconclusive_trial("Smoke::static_inconclusive", "decided while listing"),
        case("Smoke::known_bug_is_an_ignored_trial", || {
            // Checked on the value, not registered: a real ignored trial here
            // would make `-KnownBugs` report "every known bug fixed".
            let trial = known_bug(case("x", || {}));
            assert!(trial.has_ignored_flag());
            assert_eq!(trial.kind(), ff_testkit::KNOWN_BUG_KIND);
            assert!(!known_bug_if(false, case("y", || {})).has_ignored_flag());
        }),
    ];
    run(trials);
}
