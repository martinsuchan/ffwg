//! `ffsolve-rs solve <level> --layers` end to end (solver/docs/050): runs the
//! built binary so the console text can be checked. Always `--no-record`, so
//! solver/docs/ff1-results.csv is never touched.

use std::process::{Command, Output};

use ff_testkit::{Trial, case, run};

fn ffsolve(args: &[&str]) -> (i32, String, String) {
    let Output { status, stdout, stderr } = Command::new(env!("CARGO_BIN_EXE_ffsolve-rs"))
        .args(["solve"].iter().chain(args).chain(&["--no-record", "--quiet"]))
        .output()
        .expect("ffsolve-rs runs");
    (
        status.code().unwrap_or(-1),
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    )
}

fn main() {
    let trials: Vec<Trial> = vec![
        case("LayersCli::proves_the_known_solution_shortest", || {
            let (code, out, err) = ffsolve(&["start", "--layers"]);
            assert_eq!(code, 0, "{out}\n{err}");
            assert!(out.contains("layer by layer, at most 53 moves"), "{out}");
            assert!(out.contains("no solution within 53 moves: expanded "), "{out}");
            assert!(out.contains("known      so the known solution below is a shortest one"), "{out}");
            assert!(
                out.contains("solution   54 moves - verified, PROVABLY SHORTEST  (matches the bundled 54)"),
                "{out}"
            );
        }),
        case("LayersCli::finds_a_solution_within_a_looser_bound", || {
            let (code, out, err) = ffsolve(&["start", "--layers", "--bound", "60"]);
            assert_eq!(code, 0, "{out}\n{err}");
            assert!(out.contains("solved: expanded ") && !out.contains("known  "), "{out}");
            assert!(
                out.contains("solution   54 moves - verified, PROVABLY SHORTEST  (matches the bundled 54)"),
                "{out}"
            );
        }),
        case("LayersCli::a_table_made_at_once_gives_the_same_answer", || {
            let (code, out, err) = ffsolve(&["start", "--layers", "--bound", "54", "--table", "0.01"]);
            assert_eq!(code, 0, "{out}\n{err}");
            assert!(
                out.contains("solution   54 moves - verified, PROVABLY SHORTEST  (matches the bundled 54)"),
                "{out}"
            );

            let (code, out, err) = ffsolve(&["start", "--layers", "--table", "0.01", "--table-layouts", "9000000000"]);
            assert_eq!(code, 0, "{out}\n{err}");
            assert!(out.contains("solution   54 moves - verified, PROVABLY SHORTEST"), "{out}");

            let (code, out, err) = ffsolve(&["start", "--layers", "--table", "0.0001", "--forget"]);
            assert_eq!(code, 0, "{out}\n{err}");
            assert!(out.contains("no solution within 53 moves: expanded "), "{out}");
            assert!(out.contains("solution   54 moves - verified, PROVABLY SHORTEST"), "{out}");

            let (code, out, err) = ffsolve(&["start", "--layers", "--table", "100000"]);
            assert_eq!(code, 1, "{out}\n{err}");
            assert!(out.contains("memory limit reached (no room for the first table): expanded 0"), "{out}");
        }),
        case("LayersCli::a_tighter_bound_proves_only_a_bound", || {
            let (code, out, err) = ffsolve(&["start", "--layers", "--bound", "40"]);
            assert_eq!(code, 1, "{out}\n{err}");
            assert!(out.contains("bound      every solution has at least 41 moves"), "{out}");
            assert!(!out.contains("SHORTEST"), "{out}");
        }),
        case("LayersCli::a_stopped_search_claims_nothing", || {
            let (code, out, err) = ffsolve(&["start", "--layers", "--nodes", "1000"]);
            assert_eq!(code, 1, "{out}\n{err}");
            assert!(out.contains("node limit reached: expanded "), "{out}");
            assert!(!out.contains("SHORTEST"), "{out}");
        }),
        case("LayersCli::briefcase_counts_its_tutorial", || {
            for (bound, says) in [("224", "no solution within 224 moves"), ("225", "solved: expanded ")] {
                let (code, out, err) = ffsolve(&["briefcase", "--layers", "--bound", bound]);
                assert_eq!(code, 0, "{out}\n{err}");
                assert!(
                    out.contains("tutorial   takes over with the fish at (25,23) and (27,21), for 22 moves"),
                    "{out}"
                );
                assert!(out.contains(says), "{out}");
                assert!(
                    out.contains("solution   225 moves - verified, PROVABLY SHORTEST  (matches the bundled 225)"),
                    "{out}"
                );
            }
        }),
        case("LayersCli::usage_errors", || {
            for (args, message) in [
                (&["start", "--bound", "50"][..], "--bound needs --layers"),
                (&["start", "--table", "1"], "--table needs --layers"),
                (&["start", "--layers", "--table", "x"], "--table needs a number of GB (got 'x')"),
                (&["start", "--table-layouts", "1"], "--table-layouts needs --layers"),
                (&["start", "--layers", "--table-layouts", "1"], "--table-layouts needs --table"),
                (&["start", "--forget"], "--forget needs --layers"),
                (&["start", "--layers", "--forget"], "--forget needs --table"),
                (
                    &["start", "--layers", "--table", "1", "--table-layouts", "0"],
                    "--table-layouts needs a number (got '0')",
                ),
                (&["start", "--layers", "--bound", "x"], "--bound needs a number of moves"),
                (&["start", "--layers", "--weight", "2"], "--layers does not go with --weight"),
                (&["--all", "--layers"], "--layers does not go with --all"),
                (&["hanoi-simple", "--layers"], "--layers needs --bound N for 'hanoi-simple'"),
                (&["briefcase"], "only 'solve briefcase --layers' knows it"),
                (&["briefcase", "--corridor"], "only 'solve briefcase --layers' knows it"),
                (&["--levels-list", "start,briefcase"], "only 'solve briefcase --layers' knows it"),
            ] {
                let (code, out, err) = ffsolve(args);
                assert_eq!(code, 2, "{args:?}: {out}\n{err}");
                assert!(err.contains(message), "{args:?}: {err}");
            }
        }),
    ];

    run(trials);
}
