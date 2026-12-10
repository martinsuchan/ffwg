//! Port of `WindowResultsTests.cs` (the CSV parts): solver/docs/window-results.csv,
//! the window optimiser's record, kept apart from results.csv. One row per
//! level, window, stride and bound, replaced when that round is run again.
//!
//! Dropped with the workbook: the assertions on window-results.xlsx (sheet
//! names "levels"/"rounds" and the levels sheet's now/covered/complete
//! up to/largest window/limited cells and their colours).

mod common;

use common::TempDir;
use ff_testkit::{Trial, case, run};
use ffsolve::window_results::{WindowResults, WindowRound};

const CLASS: &str = "WindowResultsTests";

fn round(level: &str, window: i32, to: i32, covered: Option<i32>, limited: Option<i32>, recorded: &str) -> WindowRound {
    WindowRound::new(
        level,
        window,
        4,
        "full",
        512,
        to,
        118,
        116,
        0,
        limited,
        0,
        covered,
        None,
        Some(600),
        Some(6.0),
        571_321_444,
        2954.2,
        "",
        recorded,
    )
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();

    trials.push(case(format!("{CLASS}::Rounds_RoundTrip_AreReplacedByKey_AndTheLevelsSheetSumsThemUp"), || {
        let dir = TempDir::new("", "ffwg-window-results-");
        WindowResults::record_in(
            dir.path(),
            [
                round("pavement", 40, 512, Some(37), Some(0), "2026-11-21"),
                round("pavement", 44, 512, None, Some(2), "2026-11-21"),
                round("hanoi", 72, 432, Some(69), Some(0), "2026-11-21"),
            ],
        )
        .unwrap();
        // Run again: the same key replaces the row, it is not added.
        WindowResults::record_in(dir.path(), [round("pavement", 44, 498, None, Some(1), "2026-11-22")]).unwrap();

        let rows = WindowResults::load(dir.path()).unwrap();
        assert_eq!(rows.len(), 3);
        let again: Vec<&WindowRound> = rows.iter().filter(|r| r.level == "pavement" && r.window == 44).collect();
        assert_eq!(again.len(), 1);
        let again = again[0];
        assert_eq!(again.to, 498);
        assert_eq!(again.limited, Some(1));
        assert_eq!(again.covered, None);
        assert_eq!(again.window_seconds, Some(600));
        assert_eq!(again.node_limit, None);
        assert_eq!(again.nodes, 571_321_444);

        let csv = std::fs::read(WindowResults::csv_path(dir.path())).unwrap();
        assert_eq!(&csv[..3], [0xEF, 0xBB, 0xBF], "the CSV has a BOM, so Excel reads it as UTF-8");

        // Sorted by level, then window (C# Save's order).
        let order: Vec<(&str, i32)> = rows.iter().map(|r| (r.level.as_str(), r.window)).collect();
        assert_eq!(order, [("hanoi", 72), ("pavement", 40), ("pavement", 44)]);
    }));

    // A note edited by hand may hold a ';'. The row must still load, or the
    // next save would drop it from the record.
    trials.push(case(format!("{CLASS}::ARowWhoseNoteHoldsASemicolon_StillLoads"), || {
        let dir = TempDir::new("", "ffwg-window-results-");
        std::fs::write(
            WindowResults::csv_path(dir.path()),
            "level;window;stride;heuristic;from;to;windows;ruledOut;shortcuts;limited;notSearched;covered;nodeLimit;windowSeconds;windowMemoryGb;nodes;seconds;note;recorded\n\
             barrel;32;1;manhattan;1231;1223;1433;1429;4;;0;;5000000;;;225627053;1138.1;old run; limits not logged;2026-11-19\n",
        )
        .unwrap();
        let rows = WindowResults::load(dir.path()).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.to, 1223);
        assert_eq!(row.note, "old run, limits not logged");
        assert_eq!(row.recorded, "2026-11-19");
        assert_eq!(row.limited, None);
    }));

    run(trials);
}
