//! `ffsolve-rs solve <level> --corridor` end to end (solver/docs/044): runs the
//! built binary so the console text can be checked. Always `--no-record`
//! (corridor runs never record anyway), so solver/docs/ff1-results.csv is never
//! touched.

use std::process::{Command, Output};

use ff_testkit::{Trial, case, run};

fn ffsolve(args: &[&str]) -> (i32, String, String) {
    let Output { status, stdout, stderr } =
        Command::new(env!("CARGO_BIN_EXE_ffsolve-rs")).args(args).output().expect("ffsolve-rs runs");
    (
        status.code().unwrap_or(-1),
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    )
}

fn main() {
    let trials: Vec<Trial> = vec![
        case("CorridorCli::start_finds_54_and_solves_the_original", || {
            let (code, out, err) = ffsolve(&["solve", "start", "--corridor", "--no-record", "--quiet"]);
            assert_eq!(code, 0, "{out}\n{err}");
            assert!(out.contains("corridor   margin 1 from legacy/solution: kept "), "{out}");
            assert!(out.contains("source     also solves 'start'"), "{out}");
            assert!(
                out.contains(
                    "solution   54 moves - verified, shortest within the corridor (margin 1) - no proof for the level"
                ),
                "{out}"
            );
        }),
        case("CorridorCli::no_solution_is_a_usage_error", || {
            let (code, out, err) = ffsolve(&["solve", "hanoi-simple", "--corridor", "--no-record", "--quiet"]);
            assert_eq!(code, 2, "{out}\n{err}");
            assert!(err.contains("--corridor needs a known solution of 'hanoi-simple'"), "{err}");
        }),
        case("CorridorCli::not_with_a_batch", || {
            let (code, out, err) = ffsolve(&["solve", "--all", "--corridor", "--no-record"]);
            assert_eq!(code, 2, "{out}\n{err}");
            assert!(err.contains("--corridor runs on one level"), "{err}");
            let (code, _, _) = ffsolve(&["solve", "--levels-list", "start", "--corridor", "--no-record"]);
            assert_eq!(code, 2);
        }),
        case("CorridorCli::bad_margin_is_a_usage_error", || {
            let (code, _, err) = ffsolve(&["solve", "start", "--corridor", "--margin", "-1", "--no-record"]);
            assert_eq!(code, 2);
            assert!(err.contains("--margin"), "{err}");
        }),
    ];

    run(trials);
}
