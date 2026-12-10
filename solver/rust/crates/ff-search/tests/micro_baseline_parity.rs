//! Parity with the C# solver's node counts: every in-scope row of the C#
//! suite's `Micro/micro-baseline.csv` (read-only) - the nine A* variants on
//! the micro levels, and the `corpus:*;astar` rows - must give the same
//! status, length, expansions and stored states here. The CSV is a ratchet,
//! so a mismatch means "check against C#'s actual numbers" before calling it
//! a porting bug. The next wave replaces this with the Rust suite's own
//! baseline test (`MicroBaselineTests`).

mod common;

use std::time::Duration;

use ff_search::solver::SolveOptions;
use ff_testkit::{CsvTable, Trial, case, run};

const CLASS: &str = "MicroBaselineParity";

fn main() {
    let table = CsvTable::read(ff_testkit::micro_dir().join("micro-baseline.csv")).unwrap();
    let mut trials: Vec<Trial> = Vec::new();

    for row in &table.rows {
        let level = table.get(row, "level").to_string();
        let variant = table.get(row, "variant").to_string();
        let expected = (
            table.get(row, "status").to_string(),
            table.get(row, "length").parse::<i64>().unwrap(),
            table.get(row, "expanded").parse::<i64>().unwrap(),
            table.get(row, "stored").parse::<i64>().unwrap(),
        );

        if let Some(name) = level.strip_prefix("corpus:") {
            if variant != "astar" {
                continue;
            }

            let name = name.to_string();
            trials.push(case(format!("{CLASS}::matches_cs::{level};{variant}"), move || {
                let (_, mut solver) = common::verified_solver(&name);
                let r = solver.solve(&SolveOptions {
                    max_nodes: 3_000_000,
                    time_limit: Some(Duration::from_secs(300)),
                    ..SolveOptions::default()
                });
                let actual = (
                    common::status_of(&r).to_string(),
                    r.moves.as_ref().map_or(-1, |m| m.chars().count() as i64),
                    r.expanded,
                    r.states_stored as i64,
                );
                assert_eq!(actual, expected, "(status, length, expanded, stored) vs C#");
            }));
            continue;
        }

        if !common::variants().iter().any(|v| v.id == variant) {
            continue; // macro / items / layouts: not ported
        }

        trials.push(case(format!("{CLASS}::matches_cs::{level};{variant}"), move || {
            let micro = ff_testkit::micro_level(&level);
            let v = common::variant(&variant);
            let r = common::result(micro, v);
            let actual = (
                common::status_of(&r).to_string(),
                r.moves.as_ref().map_or(-1, |m| m.chars().count() as i64),
                r.expanded,
                r.states_stored as i64,
            );
            assert_eq!(actual, expected, "(status, length, expanded, stored) vs C#");
        }));
    }

    run(trials);
}
