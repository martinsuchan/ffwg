//! Port of `EstimateTests.cs`: the A* growth a run records and the time and
//! memory estimates ff1-results.xlsx extrapolates from it (solver/docs/042), plus
//! the window optimiser's deep runs, which go to window-results only.
//!
//! `WindowResults_DeepRow_IsNotCoverage` checks both the CSV (both rows
//! kept, the deep one marked by stride 0) and the workbook's "levels" sheet.

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::{TempDir, close, sheet_cells, temporary_corpus, xlsx_part};
use ff_search::growth_estimate::GrowthEstimate;
use ff_search::level_reduction::LevelReduction;
use ff_search::solver::{SolveOptions, Solver};
use ff_testkit::{Trial, case, corpus, run};
use ffsolve::results_estimate::ResultsEstimate;
use ffsolve::results_file::{LevelResult, ResultsFile, ResultsRow, Runs};
use ffsolve::window_results::{WindowResults, WindowRound};

const CLASS: &str = "EstimateTests";
const GB: f64 = (1u64 << 30) as f64;

fn row(bound: i32, growth: f64, best: i32, proven: bool) -> ResultsRow {
    ResultsRow {
        name: "steel".into(),
        best,
        bundled: best,
        run: Some(LevelResult {
            proven,
            method: "astar".into(),
            bound,
            expanded: 250_023_936,
            stored: 274_427_256,
            seconds: 569.7,
            growth,
            bytes_per_state: 54.5,
            ..LevelResult::default()
        }),
        ..ResultsRow::default()
    }
}

fn steel(bound: i32, growth: f64) -> ResultsRow {
    row(bound, growth, 185, false)
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    let mut add = |name: &str, body: fn()| trials.push(case(format!("{CLASS}::{name}"), body));

    add("Growth_FromExponentialMarks_IsTheFactorPerMove", || {
        // 1.1 per move from f=100, one mark per 2 moves (as parity makes it).
        let marks: Vec<(i32, i64)> = (0..20).map(|i| (100 + 2 * i, (1e6 * 1.1f64.powi(2 * i)) as i64)).collect();
        assert!(close(1.1, GrowthEstimate::from_marks(&marks), 1e-6));
    });

    add("Growth_UsesTheEndOfTheRun", || {
        // Fast growth early, slow late: the figure must describe the late part.
        let marks = [(10, 1), (20, 1_000_000), (30, 4_000_000), (40, 16_000_000)];
        // Last mark 16 M; the nearest earlier mark at most 2 M is f=20 (1 M).
        assert!(close(16f64.powf(1.0 / 20.0), GrowthEstimate::from_marks(&marks), 1e-9));
    });

    add("Growth_TooShortToTell_IsZero", || {
        assert_eq!(GrowthEstimate::from_marks(&[]), 0.0);
        assert_eq!(GrowthEstimate::from_marks(&[(50, 100)]), 0.0);
        assert_eq!(GrowthEstimate::from_marks(&[(50, 100), (60, 700)]), 0.0, "under three doublings");
        assert_eq!(GrowthEstimate::from_marks(&[(50, 100), (53, 10_000)]), 0.0, "under four moves");
    });

    add("Solver_RecordsGrowthOnAnUnfinishedRun_AndTheSameCountsAsBefore", || {
        let level = Arc::new(corpus().load_level("steel").unwrap());
        let known = corpus().try_read_solution("steel").unwrap();
        let reduction = LevelReduction::verified(&level, Some(&known)).unwrap();
        let mut solver = Solver::new(&level, Some(reduction.clone())).unwrap();
        let result = solver.solve(&SolveOptions { max_nodes: 300_000, threads: 1, ..SolveOptions::default() });

        assert!(!result.solved());
        assert!(solver.growth() > 1.0, "a run that reached several f layers measures its growth");
        assert_eq!(result.deepest_f, solver.layers().last().unwrap().0, "the last mark is the bound reported");

        let mut parallel = Solver::new(&level, Some(reduction)).unwrap();
        let again = parallel.solve(&SolveOptions { max_nodes: 300_000, threads: 4, ..SolveOptions::default() });
        assert_eq!(result.expanded, again.expanded);
        assert_eq!(solver.layers(), parallel.layers(), "serial and parallel mark the same layers");
    });

    add("Estimate_SteelFromTodaysRun", || {
        let (seconds, bytes) = ResultsEstimate::for_row(&steel(170, 1.1016)).unwrap();
        let ratio = 1.1016f64.powi(15);
        assert!(close(569.7 * ratio, seconds, 1e-6));
        assert!(close(274_427_256.0 * ratio * 54.5, bytes, 1.0));
        assert_eq!(ResultsEstimate::time(seconds), "41 min");
        assert_eq!(ResultsEstimate::memory(bytes), "59 GB");
    });

    add("Estimate_NoneWhereThereIsNothingToExtrapolate", || {
        assert!(ResultsEstimate::for_row(&steel(170, 0.0)).is_none(), "no growth recorded");
        assert!(ResultsEstimate::for_row(&row(185, 1.1, 185, true)).is_none(), "proven");
        assert!(ResultsEstimate::for_row(&steel(185, 1.1)).is_none(), "the bound is at the target");
        assert!(
            ResultsEstimate::for_row(&ResultsRow { name: "never-run".into(), best: 100, ..ResultsRow::default() })
                .is_none()
        );

        let mut shorter = steel(170, 1.1);
        shorter.bundled = 180; // the target is the shortest known solution
        assert!(close(1.1f64.powi(10) * 569.7, ResultsEstimate::for_row(&shorter).unwrap().0, 1e-6));
    });

    add("Cells_SolvedShowsWhatItTook_UnsolvedTheEstimateWithATilde", || {
        let unsolved = steel(170, 1.1016);
        assert_eq!(ResultsEstimate::time_cell(&unsolved).as_deref(), Some("~41 min"));
        assert_eq!(ResultsEstimate::memory_cell(&unsolved).as_deref(), Some("~59 GB"));

        let mut solved = ResultsRow {
            name: "stairs".into(),
            best: 163,
            bundled: 163,
            run: Some(LevelResult {
                moves: 163,
                proven: true,
                bound: 163,
                stored: 23_552_378,
                seconds: 105.2,
                bytes_per_state: 45.6,
                ..LevelResult::default()
            }),
            ..ResultsRow::default()
        };
        assert_eq!(ResultsEstimate::time_cell(&solved).as_deref(), Some("1.8 min"));
        assert_eq!(ResultsEstimate::memory_cell(&solved).as_deref(), Some("1.0 GB"));

        solved.run.as_mut().unwrap().bytes_per_state = 0.0; // solved before bytes per state was recorded
        assert!(ResultsEstimate::memory_cell(&solved).is_none());
        assert!(ResultsEstimate::time_cell(&steel(170, 0.0)).is_none(), "unsolved, no growth: blank");
    });

    add("Merge_AnEqualRunThatMeasuredItsMemory_ReplacesOneThatDidNot", || {
        let mut runs: Runs = HashMap::from([(
            "stairs".to_string(),
            LevelResult {
                moves: 163,
                proven: true,
                bound: 163,
                stored: 23_552_378,
                seconds: 105.2,
                ..Default::default()
            },
        )]);
        ResultsFile::merge(
            &mut runs,
            "stairs",
            LevelResult {
                moves: 163,
                proven: true,
                bound: 163,
                stored: 20_000_000,
                seconds: 30.0,
                bytes_per_state: 45.0,
                ..Default::default()
            },
        );
        assert_eq!(runs["stairs"].bytes_per_state, 45.0);
        assert_eq!(runs["stairs"].stored, 20_000_000);

        // Once measured, an equal run does not churn the record.
        ResultsFile::merge(
            &mut runs,
            "stairs",
            LevelResult {
                moves: 163,
                proven: true,
                bound: 163,
                stored: 1,
                seconds: 1.0,
                bytes_per_state: 50.0,
                ..Default::default()
            },
        );
        assert_eq!(runs["stairs"].bytes_per_state, 45.0);
    });

    add("Merge_TheSameBoundWithGrowth_ReplacesARunWithout", || {
        let mut runs: Runs = HashMap::from([(
            "computer".to_string(),
            LevelResult {
                method: "astar".into(),
                bound: 135,
                expanded: 420_000_000,
                status: "node limit reached".into(),
                ..Default::default()
            },
        )]);
        ResultsFile::merge(
            &mut runs,
            "computer",
            LevelResult {
                method: "astar".into(),
                bound: 135,
                expanded: 433_848_320,
                growth: 1.0724,
                bytes_per_state: 36.0,
                status: "memory limit reached (free RAM)".into(),
                ..Default::default()
            },
        );
        assert!(close(1.0724, runs["computer"].growth, 1e-9));
        assert_eq!(runs["computer"].expanded, 433_848_320);

        // Already measured: an equal bound does not churn the record.
        ResultsFile::merge(
            &mut runs,
            "computer",
            LevelResult { method: "astar".into(), bound: 135, expanded: 1, growth: 1.5, ..Default::default() },
        );
        assert!(close(1.0724, runs["computer"].growth, 1e-9));
    });

    add("Merge_ALowerBoundWithGrowth_OnlyFillsTheGrowthIn", || {
        let mut runs: Runs = HashMap::from([(
            "hanoi".to_string(),
            LevelResult {
                method: "astar".into(),
                bound: 273,
                expanded: 400_000_000,
                status: "node limit reached".into(),
                ..Default::default()
            },
        )]);
        ResultsFile::merge(
            &mut runs,
            "hanoi",
            LevelResult {
                method: "astar".into(),
                bound: 272,
                expanded: 378_826_752,
                growth: 1.0302,
                bytes_per_state: 40.0,
                ..Default::default()
            },
        );
        assert_eq!(runs["hanoi"].bound, 273);
        assert_eq!(runs["hanoi"].expanded, 400_000_000, "the record stays the higher bound's run");
        assert!(close(1.0302, runs["hanoi"].growth, 1e-9));
        assert_eq!(runs["hanoi"].bytes_per_state, 40.0);
    });

    add("Estimate_Formats", || {
        assert_eq!(ResultsEstimate::time(0.4), "0.4 s");
        assert_eq!(ResultsEstimate::time(30.0), "30 s");
        assert_eq!(ResultsEstimate::time(5.2 * 60.0), "5.2 min");
        assert_eq!(ResultsEstimate::time(40.0 * 60.0), "40 min");
        assert_eq!(ResultsEstimate::time(5.2 * 3600.0), "5.2 h");
        assert_eq!(ResultsEstimate::time(3.1 * 86400.0), "3.1 days");
        assert_eq!(ResultsEstimate::time(12.0 * 365.25 * 86400.0), "12 years");
        assert_eq!(ResultsEstimate::time(1e300 * 1e10), "> 100 years");

        assert_eq!(ResultsEstimate::memory(850.0 * 1024.0 * 1024.0), "850 MB");
        assert_eq!(ResultsEstimate::memory(5.2 * GB), "5.2 GB");
        assert_eq!(ResultsEstimate::memory(58.0 * GB), "58 GB");
        assert_eq!(ResultsEstimate::memory(1.4 * 1024.0 * GB), "1.4 TB");
        assert_eq!(ResultsEstimate::memory(f64::INFINITY), "> 1 PB");
    });

    add("ResultsCsv_RoundTripsGrowth_ReadsOldFiles_AndMergeCarriesIt", || {
        let (corpus, _root) = temporary_corpus();
        let run = LevelResult {
            method: "astar".into(),
            bound: 170,
            stored: 10,
            growth: 1.1016,
            bytes_per_state: 54.5,
            status: "memory limit reached (free RAM)".into(),
            ..Default::default()
        };
        ResultsFile::save(&corpus, &HashMap::from([("steel".to_string(), run.clone())]), None).unwrap();
        let back = ResultsFile::load(corpus.docs_dir()).unwrap().remove("steel").unwrap();
        assert!(close(1.1016, back.growth, 1e-9));
        assert!(close(54.5, back.bytes_per_state, 1e-9));

        // A file from before the columns existed still loads, growth unknown.
        let path = ResultsFile::path_for(corpus.docs_dir());
        std::fs::write(
            &path,
            "name;derivedFrom;branch;best;bestAuthor;bundled;our;width;height;items;proven;method;source;bound;expanded;stored;seconds;status;recorded\n\
             steel;;UFO;185;x;185;;42;25;23;no;astar;;166;208800067;232194139;1801,3;node limit reached;2026-11-19\n",
        )
        .unwrap();
        let old = ResultsFile::load(corpus.docs_dir()).unwrap().remove("steel").unwrap();
        assert_eq!(old.bound, 166);
        assert_eq!(old.growth, 0.0);

        // A higher bound brings its growth along.
        let mut runs: Runs = HashMap::from([("steel".to_string(), old)]);
        ResultsFile::merge(&mut runs, "steel", run);
        assert_eq!(runs["steel"].bound, 170);
        assert!(close(1.1016, runs["steel"].growth, 1e-9));
        assert!(close(54.5, runs["steel"].bytes_per_state, 1e-9));
    });

    add("WindowResults_DeepRow_IsNotCoverage", || {
        let dir = TempDir::new("", "ffwg-window-results-");
        let facts = |_: &str| (1541, 1999);
        WindowResults::record_in(
            dir.path(),
            &facts,
            [
                WindowRound::new(
                    "map",
                    40,
                    4,
                    "full",
                    1999,
                    1999,
                    500,
                    500,
                    0,
                    Some(0),
                    0,
                    Some(37),
                    None,
                    None,
                    None,
                    1000,
                    10.0,
                    "",
                    "2026-11-21",
                ),
                WindowRound::new(
                    "map",
                    120,
                    0,
                    "full",
                    1999,
                    1997,
                    30,
                    27,
                    1,
                    Some(2),
                    0,
                    None,
                    None,
                    None,
                    Some(8.0),
                    5000,
                    50.0,
                    "deep",
                    "2026-11-22",
                ),
            ],
        )
        .unwrap();

        let rows = WindowResults::load(dir.path()).unwrap();
        assert_eq!(rows.len(), 2, "both rows are kept");
        assert!(!rows[0].is_deep() && rows[0].covered == Some(37), "covered: from the full round only");
        assert!(rows[1].is_deep() && rows[1].covered.is_none() && rows[1].to == 1997, "the deep run shortened it");

        let text = std::fs::read_to_string(WindowResults::csv_path(dir.path())).unwrap();
        assert_eq!(
            text,
            "\u{feff}level;window;stride;heuristic;from;to;windows;ruledOut;shortcuts;limited;notSearched;covered;nodeLimit;windowSeconds;windowMemoryGb;nodes;seconds;note;recorded\n\
             map;40;4;full;1999;1999;500;500;0;0;0;37;;;;1000;10.0;;2026-11-21\n\
             map;120;0;full;1999;1997;30;27;1;2;0;;;;8;5000;50.0;deep;2026-11-22\n"
        );

        let xlsx = std::fs::read(WindowResults::xlsx_path(dir.path())).unwrap();
        let cells = sheet_cells(&xlsx_part(&xlsx, "xl/worksheets/sheet1.xml"));
        assert_eq!(cells["D2"].value, "1997", "now: the deep run shortened it");
        assert_eq!(cells["E2"].value, "37", "covered: from the full round only");
        assert_eq!(cells["F2"].value, "40", "complete up to: not the deep run's 120");
        assert_eq!(cells["G2"].value, "40", "largest window: of the full rounds");
        assert_eq!(cells["K2"].value, "2", "both rows count as rounds");
    });

    run(trials);
}
