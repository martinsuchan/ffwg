//! Port of `ResultsFileTests.cs`: the results table (solver/docs/results.csv)
//! accumulates weeks of search, and nothing else in the project can
//! reconstruct it. These cover a write that mangles a field and a merge that
//! throws away a better result.
//!
//! Not ported (results.xlsx is C#'s job): `TheWorkbookShowsOfficialLevelsFormatted`
//! and `SavingAlsoWritesTheWorkbook`. Rust-only: `RecordWaitsForTheLock`, the
//! lock-file protocol shared with C#.

mod common;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use common::{close, temporary_corpus};
use ff_testkit::{Trial, case, corpus, run};
use ffsolve::results_file::{LevelResult, ResultsFile, Runs};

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
