//! Shared support for the Rust port's integration tests (the C# suite's
//! `TestCorpus`, CSV reading and data-driven test plumbing).
//!
//! Integration tests use [libtest-mimic](libtest_mimic) with `harness = false`,
//! because most cases are generated at run time (81 levels, 18 micro levels,
//! 12 scenarios). A test file looks like:
//!
//! ```no_run
//! use ff_testkit::{case, run};
//!
//! fn main() {
//!     let corpus = ff_testkit::corpus();
//!     let trials = corpus
//!         .level_names()
//!         .unwrap()
//!         .iter()
//!         .map(|name| {
//!             let name = name.clone();
//!             case(format!("LevelTests::loads::{name}"), move || {
//!                 ff_testkit::corpus().load_level(&name).unwrap();
//!             })
//!         })
//!         .collect();
//!     run(trials);
//! }
//! ```
//!
//! Mapping of MSTest concepts:
//! - a test case name is `Class::method::case`, copying the MSTest names;
//! - `[TestCategory("KnownBug")]` -> [`known_bug`]: an ignored trial (kind
//!   `KnownBug`), run only with `cargo test -- --ignored`
//!   (`scripts\build-solver-rs.ps1 -KnownBugs`);
//! - `Assert.Inconclusive(msg)` -> return [`inconclusive`]`(msg)` from an
//!   [`ignorable`] trial (reported as ignored, with the message), or build
//!   a static one with [`inconclusive_trial`];
//! - golden files (outputs the suite pins, `UPDATE_BASELINE=1` regenerates):
//!   [`golden`];
//! - assertions: plain `assert!`/`assert_eq!` (libtest-mimic catches the panic
//!   and fails the trial) or `Err(Failed)` from a [`trial`].

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ff_physics::Corpus;
pub use libtest_mimic::{Arguments, Completion, Failed, Trial};

pub mod golden;
pub mod micro;
pub use micro::{MicroLevel, TrapOutcome, XorShift, fnv1a_utf16, micro_level, micro_level_names, micro_levels};

/// The libtest-mimic kind printed for known-bug trials (`test [KnownBug] name`).
pub const KNOWN_BUG_KIND: &str = "KnownBug";

// --- Corpus ---------------------------------------------------------------

/// The shared, resolved-once level corpus (C# `TestCorpus.Instance`).
/// Resolving walks the directory tree and reading index.json touches the disk,
/// so it happens once per test binary. Starts from the test executable (inside
/// `solver/rust/target`), then the working directory, then this crate's
/// manifest directory. Panics if the repository cannot be found.
pub fn corpus() -> &'static Corpus {
    static CORPUS: OnceLock<Corpus> = OnceLock::new();
    CORPUS.get_or_init(|| {
        Corpus::resolve_from(None, None, &search_starts()).unwrap_or_else(|e| panic!("test corpus: {e}"))
    })
}

/// The repository root (the directory holding `solver/` and `legacy/`).
pub fn repo_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        Corpus::find_repo_root(&search_starts()).expect("could not locate the repository root from the test binary")
    })
}

/// `repo_root()` joined with a `/`-separated relative path.
pub fn repo_path(relative: &str) -> PathBuf {
    relative.split('/').fold(repo_root().to_path_buf(), |p, part| p.join(part))
}

/// `solver/tests/FishFillets.Physics.Tests/Micro` - the C# suite's micro
/// directory, read in place (the micro levels, and physics-digest.csv while
/// `tests-data/physics-digest.csv` does not exist).
pub fn micro_dir() -> PathBuf {
    repo_path("solver/tests/FishFillets.Physics.Tests/Micro")
}

/// The micro levels (`Micro/Levels/*.lvl`), read in place.
pub fn micro_levels_dir() -> PathBuf {
    micro_dir().join("Levels")
}

/// `solver/rust/tests-data` - data the Rust suite owns (the
/// `micro/micro-baseline.csv` ratchet, the `golden/` files).
pub fn rust_tests_data_dir() -> PathBuf {
    repo_path("solver/rust/tests-data")
}

/// Every `*.lvl` file in `dir`, sorted by file name (ordinal).
pub fn lvl_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "lvl"))
        .collect();
    files.sort();
    files
}

fn search_starts() -> Vec<PathBuf> {
    let mut starts = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        starts.push(dir);
    }

    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }

    starts.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    starts
}

// --- CSV ------------------------------------------------------------------

/// A `;`-separated file as the C# tests read it (`File.ReadAllLines` +
/// `Split(';')`): a header row, then data rows. Blank lines are skipped, a UTF-8
/// BOM and `\r` line ends are tolerated, fields are not trimmed or unquoted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CsvTable {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl CsvTable {
    /// Reads `path`; an empty file gives an empty header and no rows.
    pub fn read(path: impl AsRef<Path>) -> io::Result<CsvTable> {
        Ok(Self::parse(&std::fs::read_to_string(path)?))
    }

    /// Parses CSV text (first non-blank line = header).
    pub fn parse(text: &str) -> CsvTable {
        let mut lines = read_rows(text).into_iter();
        let header = lines.next().unwrap_or_default();
        CsvTable { header, rows: lines.collect() }
    }

    /// The index of the column named `name`.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.header.iter().position(|h| h == name)
    }

    /// `row[column(name)]`; panics if the column or the field is missing.
    pub fn get<'a>(&self, row: &'a [String], name: &str) -> &'a str {
        let c = self.column(name).unwrap_or_else(|| panic!("no CSV column '{name}' in {:?}", self.header));
        row.get(c).map(String::as_str).unwrap_or_else(|| panic!("CSV row {row:?} has no field '{name}'"))
    }
}

/// Splits `;`-separated text into rows of fields (no header handling).
pub fn read_rows(text: &str) -> Vec<Vec<String>> {
    text.strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split(';').map(str::to_string).collect())
        .collect()
}

// --- Trials ---------------------------------------------------------------

/// A trial whose body asserts by panicking (`assert!`, `unwrap`).
pub fn case<F>(name: impl Into<String>, body: F) -> Trial
where
    F: FnOnce() + Send + 'static,
{
    Trial::test(name, move || {
        body();
        Ok(())
    })
}

/// A trial whose body returns `Err(Failed)` (or panics) to fail.
pub fn trial<F>(name: impl Into<String>, body: F) -> Trial
where
    F: FnOnce() -> Result<(), Failed> + Send + 'static,
{
    Trial::test(name, body)
}

/// A trial that can decide at run time to be inconclusive: return
/// `Ok(Completion::Completed)` on success or [`inconclusive`]`(msg)`.
pub fn ignorable<F>(name: impl Into<String>, body: F) -> Trial
where
    F: FnOnce() -> Result<Completion, Failed> + Send + 'static,
{
    Trial::ignorable_test(name, body)
}

/// C# `Assert.Inconclusive(message)`: reported as ignored, with the message.
pub fn inconclusive(message: impl ToString) -> Result<Completion, Failed> {
    Ok(Completion::ignored_with(message))
}

/// A trial that is always inconclusive (decided while building the list).
pub fn inconclusive_trial(name: impl Into<String>, message: impl Into<String>) -> Trial {
    let message = message.into();
    Trial::ignorable_test(name, move || inconclusive(message))
}

/// `[TestCategory("KnownBug")]`: a check pinned to an open finding, expected to
/// fail until the fix lands. Ignored in the normal run; runs with
/// `cargo test -- --ignored`. When one goes green, delete its `known-bug:` entry.
pub fn known_bug(trial: Trial) -> Trial {
    trial.with_ignored_flag(true).with_kind(KNOWN_BUG_KIND)
}

/// `known_bug` or the trial unchanged, by a flag (for data-driven lists where
/// some rows are known bugs).
pub fn known_bug_if(is_known_bug: bool, trial: Trial) -> Trial {
    if is_known_bug { known_bug(trial) } else { trial }
}

/// Parses the command line (the libtest flags `cargo test` passes on), runs the
/// trials and exits with libtest's exit code.
pub fn run(trials: Vec<Trial>) -> ! {
    libtest_mimic::run(&Arguments::from_args(), trials).exit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_parsing() {
        let table = CsvTable::parse("\u{feff}level;steps;digest\r\ncorpus:a;6000;ff\r\n\r\nb;1;\n");
        assert_eq!(table.header, ["level", "steps", "digest"]);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.get(&table.rows[0], "digest"), "ff");
        assert_eq!(table.get(&table.rows[1], "digest"), "");
        assert_eq!(table.column("missing"), None);
    }
}
