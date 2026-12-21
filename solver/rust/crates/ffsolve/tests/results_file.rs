//! Port of `ResultsFileTests.cs`: the results table (solver/docs/ff1-results.csv)
//! accumulates weeks of search, and nothing else in the project can
//! reconstruct it. These cover a write that mangles a field and a merge that
//! throws away a better result.
//!
//! Rust-only: `RecordWaitsForTheLock`, the lock-file protocol shared with C#.

mod common;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use common::{close, sheet_cells, temporary_corpus, xlsx_part};
use ff_testkit::{Trial, case, corpus, run};
use ffsolve::results_file::{LevelResult, ResultsFile, ResultsRow, Runs};
use ffsolve::results_workbook::ResultsWorkbook;

const CLASS: &str = "ResultsFileTests";

fn one(name: &str, run: LevelResult) -> Runs {
    HashMap::from([(name.to_string(), run)])
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();

    trials.push(case(format!("{CLASS}::ARecordedRunSurvivesTheRoundTrip"), || {
        let (corpus, _root) = temporary_corpus();
        let run = LevelResult {
            moves: 163,
            proven: true,
            method: "astar".into(),
            source: "hanoi-simple".into(),
            bound: 163,
            expanded: 22_581_029,
            stored: 23_552_378,
            seconds: 105.2,
            // Deliberately awkward: a comma would split the row and a quote
            // would end the field early, if either were written raw.
            status: "solved, \"eventually\"".into(),
            recorded: "2026-08-15".into(),
            ..LevelResult::default()
        };

        ResultsFile::save(&corpus, &one("test-level", run.clone()), None).unwrap();
        let read = ResultsFile::load(corpus.docs_dir()).unwrap();

        assert_eq!(
            Some(ResultsFile::culture_separator()),
            ResultsFile::detect_separator(&ResultsFile::path_for(corpus.docs_dir())).unwrap(),
            "a new file should follow the local Windows list separator"
        );

        let back = read.get("test-level").expect("the run should read back");
        assert_eq!(back.moves, run.moves);
        assert!(back.proven);
        assert_eq!(back.method, run.method);
        assert_eq!(back.source, run.source);
        assert_eq!(back.bound, run.bound);
        assert_eq!(back.expanded, run.expanded);
        assert_eq!(back.stored, run.stored);
        assert!(close(run.seconds, back.seconds, 0.05));
        assert_eq!(back.status, run.status);
        assert_eq!(back.recorded, run.recorded);
    }));

    // Every save also writes ff1-results.xlsx: official levels only, typed cells,
    // a frozen header, an AutoFilter, a green "our" where we hold the best
    // known solution (and a green "bundled" where the archive's already is),
    // and the same bytes for the same table.
    trials.push(case(format!("{CLASS}::TheWorkbookShowsOfficialLevelsFormatted"), || {
        let run = |moves| LevelResult {
            moves,
            proven: true,
            method: "astar".into(),
            bound: moves,
            expanded: 22_581_029,
            stored: 23_552_378,
            seconds: 105.2,
            status: "solved & <checked>".into(),
            recorded: "2026-08-15".into(),
            ..Default::default()
        };
        let row = |name: &str, branch: &str, best, bundled, moves, order, is_derived| ResultsRow {
            number: if is_derived || order == i32::MAX { 0 } else { order },
            name: name.into(),
            branch: branch.into(),
            best,
            bundled,
            run: Some(run(moves)),
            order,
            is_derived,
            ..Default::default()
        };
        let rows = vec![
            row("record", "Fish House", 170, 175, 163, 1, false),
            row("behind", "Fish House", 100, 100, 110, 2, false),
            row("record-simple", "", 170, 0, 163, 1, true),
            row("hand-made", "", 0, 0, 12, i32::MAX, false),
        ];

        let first = ResultsWorkbook::write(&rows);
        assert_eq!(first, ResultsWorkbook::write(&rows), "the same table should give the same bytes");
        for part in ["[Content_Types].xml", "xl/workbook.xml", "xl/styles.xml", "xl/worksheets/sheet1.xml"] {
            xlsx_part(&first, part);
        }

        let sheet = xlsx_part(&first, "xl/worksheets/sheet1.xml");
        assert!(sheet.contains("<pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/>"));
        // Header + the two official levels; the simplified copy and the custom room are left out.
        assert!(sheet.contains("<autoFilter ref=\"A1:R3\"/>"));

        let cells = sheet_cells(&sheet);
        let header: Vec<&str> = (0..18).map(|i| cells[&format!("{}1", (b'A' + i) as char)].value.as_str()).collect();
        assert_eq!(
            header,
            [
                "#", "name", "branch", "best", "bundled", "our", "width", "height", "items", "proven", "bound", "bound %",
                "expanded", "stored", "time", "memory", "status", "recorded"
            ]
        );

        // Numbered as in the hall of fame.
        assert_eq!(cells["A2"].value, "1");
        assert_eq!(cells["A3"].value, "2");
        assert_eq!(cells["B2"].value, "record");
        assert_eq!(cells["B3"].value, "behind");
        // Counts are numbers (no t= attribute) in the thousands-separator style.
        assert_eq!(cells["M2"].value, "22581029");
        assert_eq!(cells["M2"].t, None);
        assert_eq!(cells["M2"].s.as_deref(), Some("2"));
        assert_eq!(cells["O2"].value, "1.8 min");
        assert_eq!(cells["O2"].s.as_deref(), Some("7"), "a proven level's time is green");
        // 2026-08-15 as an Excel date serial.
        assert_eq!(cells["R2"].value, "46249");
        assert_eq!(cells["Q2"].value, "solved & <checked>");
        // The bound as a share of the shortest known solution, in the percent style:
        // 163 of our 163 (shorter than the record 170); 110 of the record 100.
        assert_eq!(cells["L2"].value, "1");
        assert_eq!(cells["L3"].value, "1.1");
        assert_eq!(cells["L2"].s.as_deref(), Some("6"));
        // Green where our 163 beats the record 170; plain where 110 trails 100.
        assert_eq!(cells["F2"].s.as_deref(), Some("5"));
        assert_eq!(cells["F3"].s.as_deref(), Some("2"));
        // The same for the bundled solution: 175 trails the record 170, 100 equals the record 100.
        assert_eq!(cells["E2"].s.as_deref(), Some("2"));
        assert_eq!(cells["E3"].s.as_deref(), Some("5"));
    }));

    trials.push(case(format!("{CLASS}::SavingAlsoWritesTheWorkbook"), || {
        let (corpus, _root) = temporary_corpus();
        let solved = LevelResult { moves: 10, status: "solved".into(), method: "astar".into(), ..Default::default() };
        ResultsFile::save(&corpus, &one("test-level", solved), None).unwrap();
        assert!(ResultsWorkbook::path_for(corpus.docs_dir()).is_file(), "a save should write the workbook too");
    }));

    trials.push(case(format!("{CLASS}::SavingKeepsThePreviousTableAsABackup"), || {
        let (corpus, _root) = temporary_corpus();
        let solved =
            |moves| LevelResult { moves, status: "solved".into(), method: "astar".into(), ..Default::default() };
        ResultsFile::save(&corpus, &one("test-level", solved(10)), Some(',')).unwrap();
        ResultsFile::save(&corpus, &one("test-level", solved(9)), Some(',')).unwrap();

        let mut backup = ResultsFile::path_for(corpus.docs_dir()).into_os_string();
        backup.push(".bak");
        let text = std::fs::read_to_string(&backup).expect("the previous table should be kept");
        assert!(text.contains(",10,"));
    }));

    // A Czech or German Windows opens a comma-separated CSV as a single
    // column, so the file follows the local list separator - and then has to
    // keep parsing, including its one decimal column, whichever machine reads it.
    for (label, separator) in [("comma", ','), ("semicolon", ';'), ("tab", '\t')] {
        trials.push(case(format!("{CLASS}::AnySeparatorRoundTripsAndSticks::{label}"), move || {
            let (corpus, _root) = temporary_corpus();
            let run = LevelResult {
                moves: 66,
                bound: 66,
                seconds: 171.6,
                method: "astar".into(),
                status: "solved".into(),
                ..Default::default()
            };

            ResultsFile::save(&corpus, &one("test-level", run), Some(separator)).unwrap();

            let path = ResultsFile::path_for(corpus.docs_dir());
            assert_eq!(ResultsFile::detect_separator(&path).unwrap(), Some(separator));
            assert!(close(171.6, ResultsFile::load(corpus.docs_dir()).unwrap()["test-level"].seconds, 0.05));

            // Writing again without naming a separator must not reflow the file.
            ResultsFile::save(&corpus, &ResultsFile::load(corpus.docs_dir()).unwrap(), None).unwrap();
            assert_eq!(ResultsFile::detect_separator(&path).unwrap(), Some(separator), "the separator should stick");
            assert!(close(171.6, ResultsFile::load(corpus.docs_dir()).unwrap()["test-level"].seconds, 0.05));
        }));
    }

    trials.push(case(format!("{CLASS}::ADecimalWrittenByAnyLocaleReadsBack"), || {
        let (corpus, _root) = temporary_corpus();
        let path = ResultsFile::path_for(corpus.docs_dir());
        std::fs::create_dir_all(corpus.docs_dir()).unwrap();
        std::fs::write(&path, "name;our;seconds;status\ntest-level;66;171,6;solved\n").unwrap();
        assert!(close(171.6, ResultsFile::load(corpus.docs_dir()).unwrap()["test-level"].seconds, 0.05));

        std::fs::write(&path, "name,our,seconds,status\ntest-level,66,171.6,solved\n").unwrap();
        assert!(close(171.6, ResultsFile::load(corpus.docs_dir()).unwrap()["test-level"].seconds, 0.05));
    }));

    trials.push(case(format!("{CLASS}::MergeKeepsTheShorterSolutionAndTheHigherBound"), || {
        let mut runs = one(
            "level",
            LevelResult { moves: 0, bound: 57, status: "time limit reached".into(), ..Default::default() },
        );

        // An unproven solution found on a simplified room carries no bound of
        // its own - the bound already recorded against the real level must survive it.
        ResultsFile::merge(
            &mut runs,
            "level",
            LevelResult { moves: 59, proven: false, source: "level-simple".into(), ..Default::default() },
        );
        assert_eq!(runs["level"].moves, 59);
        assert_eq!(runs["level"].bound, 57, "the earlier bound must not be lost");

        // A longer answer never displaces a shorter one...
        ResultsFile::merge(&mut runs, "level", LevelResult { moves: 61, proven: true, ..Default::default() });
        assert_eq!(runs["level"].moves, 59);

        // ...but a proof at the same length does, since it says more.
        ResultsFile::merge(
            &mut runs,
            "level",
            LevelResult { moves: 59, proven: true, bound: 59, ..Default::default() },
        );
        assert!(runs["level"].proven);
        assert_eq!(runs["level"].bound, 59);
    }));

    // A layer search with a low bound (solver/docs/050) raises the bound of an
    // unsolved level, and the estimate goes on from there with A*'s growth.
    trials.push(case(format!("{CLASS}::AHigherBoundFromALayerSearchKeepsTheGrowth"), || {
        let astar = LevelResult { method: "astar".into(), bound: 57, stored: 900, growth: 1.04, ..Default::default() };
        let mut runs = one("level", astar);
        let layers = LevelResult { method: "layers".into(), bound: 63, stored: 1200, ..Default::default() };
        ResultsFile::merge(&mut runs, "level", layers);
        let row = &runs["level"];
        assert_eq!((row.method.as_str(), row.bound, row.stored, row.growth), ("layers", 63, 1200, 1.04));
    }));

    // A proof that the known solution is shortest, then a solution found at that length.
    trials.push(case(format!("{CLASS}::OurOwnSolutionReplacesAProofAboutTheKnownOne"), || {
        let run = |status: &str, seconds| LevelResult {
            moves: 83,
            proven: true,
            method: "layers".into(),
            bound: 83,
            seconds,
            status: status.into(),
            bytes_per_state: 3.4,
            ..Default::default()
        };
        let mut runs = one("level", run("known solution proven shortest", 10.0));
        ResultsFile::merge(&mut runs, "level", run("solved", 20.0));
        assert_eq!((runs["level"].status.as_str(), runs["level"].seconds), ("solved", 20.0));

        // Not the other way round.
        ResultsFile::merge(&mut runs, "level", run("known solution proven shortest", 10.0));
        assert_eq!((runs["level"].status.as_str(), runs["level"].seconds), ("solved", 20.0));
    }));

    // The branch and play-order columns come from the game's own Lua; this
    // checks the parse against the real corpus rather than a fixture.
    trials.push(case(format!("{CLASS}::EveryLevelOnTheWorldMapHasABranch"), || {
        let map = corpus().world_map();
        assert!(map.len() > 75, "worldmap.lua should yield every level node");

        for level in corpus().level_names().unwrap() {
            // 'ending' is the post-game level and is not a map node.
            if level == "ending" {
                continue;
            }

            let place = map.get(level).unwrap_or_else(|| panic!("{level} is missing from the world map"));
            assert!(!place.branch.is_empty(), "{level} has no branch name");
        }

        assert_eq!(map["start"].branch, "Fish House");
        assert_eq!(map["start"].order, 0, "start is the first node in worldmap.lua");
        assert_eq!(map["wreck"].branch, "Ship Wrecks");
    }));

    // Rust-only: while another process holds docs/.results.lock (C# opens it
    // with FileShare.None), a record waits and retries instead of racing it.
    trials.push(case(format!("{CLASS}::RecordWaitsForTheLock"), || {
        let (corpus, _root) = temporary_corpus();
        std::fs::create_dir_all(corpus.docs_dir()).unwrap();
        let lock_path = corpus.docs_dir().join(".results.lock");
        let holder = hold_lock(&lock_path);

        let started = Instant::now();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(holder);
        });
        ResultsFile::record(
            &corpus,
            "test-level",
            LevelResult { moves: 5, status: "solved".into(), ..Default::default() },
        )
        .unwrap();
        release.join().unwrap();

        assert!(started.elapsed() >= Duration::from_millis(250), "the write should have waited for the lock");
        assert_eq!(ResultsFile::load(corpus.docs_dir()).unwrap()["test-level"].moves, 5);
    }));

    run(trials);
}

/// Opens the lock file the way C# does (`FileShare.None`).
fn hold_lock(path: &std::path::Path) -> std::fs::File {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
        options.open(path).unwrap()
    }
    #[cfg(not(windows))]
    {
        let file = options.open(path).unwrap();
        file.lock().unwrap();
        file
    }
}
