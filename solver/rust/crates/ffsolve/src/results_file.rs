//! Port of `ResultsFile.cs`: solver/docs/ff1-results.csv, the running record of
//! what the solver has achieved, updated by the solver itself rather than by
//! hand.
//!
//! The file is shared with the C# `ffsolve`: same columns, same separator and
//! decimal rules, same BOM and LF line ends, the same `.bak` / `.tmp` files and
//! the same lock file (`docs/.results.lock`, opened exclusively: share mode 0
//! on Windows, as .NET's `FileShare.None`; `flock` elsewhere, as .NET on Unix),
//! so a C# and a Rust process never write it at once and either can read what
//! the other wrote. Output is byte-identical to C#'s for the same record.
//!
//! Every save also rewrites ff1-results.xlsx ([`ResultsWorkbook`]), the formatted
//! view of the same table; a workbook that cannot be written (open in Excel)
//! is a warning, never an error.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ff_physics::{Corpus, LevelLoader};
use ff_search::layer_search::LayerResult;
use ff_search::solver::{SolveResult, Solver};

use crate::cli::parse_int;
use crate::errln;
use crate::format::{cs_round, custom, fixed};
use crate::results_workbook::ResultsWorkbook;
use crate::windows_locale::WindowsLocale;

/// What the solver has managed on one level (C# `LevelResult`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LevelResult {
    /// Shortest solution found so far, or 0 if none.
    pub moves: i32,
    /// Whether that length was proven shortest (plain A* at weight 1, or layers).
    pub proven: bool,
    /// "astar" | "layers" (Rust only, solver/docs/050) | "macro" | "window" - how
    /// it was found.
    pub method: String,
    /// The level the search actually ran on, when that is not this level: a
    /// hand-simplified room (docs/006) whose answer was replayed against the
    /// real level and passed. Empty for a result found on the level itself.
    pub source: String,
    /// Best lower bound reached, in moves. Meaningful even when unsolved.
    pub bound: i32,
    pub expanded: i64,
    pub stored: i64,
    pub seconds: f64,
    pub status: String,
    pub recorded: String,
    /// A* only, unsolved runs: the factor the expansion count grew by per +1
    /// of the bound near the end of the run (solver/docs/042); 0 when unknown.
    pub growth: f64,
    /// The search's own bytes per stored state at the end of the run; 0 when unknown.
    pub bytes_per_state: f64,
}

impl LevelResult {
    /// C# Program.cs `ToRecord(result, approximate: false, solver: solver)`:
    /// one plain A* search as a record entry. Call before the solver is dropped.
    pub fn from_solve(result: &SolveResult, solver: &Solver) -> LevelResult {
        LevelResult {
            // Growth only matters where there is still a bound to extrapolate from.
            growth: if result.solved() { 0.0 } else { cs_round(solver.growth(), 4) },
            bytes_per_state: if result.states_stored == 0 {
                0.0
            } else {
                cs_round(solver.memory_bytes() as f64 / result.states_stored as f64, 1)
            },
            moves: result.moves.as_deref().map_or(0, |m| m.encode_utf16().count() as i32),
            proven: result.solved() && result.optimal,
            method: "astar".to_string(),
            source: String::new(),
            bound: result.deepest_f,
            expanded: result.expanded,
            stored: result.states_stored as i64,
            seconds: cs_round(result.elapsed.as_secs_f64(), 1),
            status: result.status.clone(),
            recorded: today_utc(),
        }
    }

    /// One finished layer search (solver/docs/050). `moves` is a solution that it
    /// proved shortest: found by it, or known before.
    pub fn from_layers(result: &LayerResult, moves: Option<&str>) -> LevelResult {
        LevelResult {
            moves: moves.map_or(0, |m| m.encode_utf16().count() as i32),
            proven: moves.is_some(),
            method: LAYERS.to_string(),
            source: String::new(),
            bound: result.least_moves,
            expanded: result.expanded as i64,
            stored: result.stored as i64,
            seconds: cs_round(result.elapsed.as_secs_f64(), 1),
            status: if moves.is_some() && result.moves.is_none() {
                KNOWN_IS_SHORTEST.to_string()
            } else {
                result.status.clone()
            },
            recorded: today_utc(),
            growth: 0.0,
            bytes_per_state: cs_round(result.bytes as f64 / result.stored as f64, 1),
        }
    }
}

const LAYERS: &str = "layers";

/// The status of a layer search that found nothing shorter than the known
/// solution, as opposed to "solved", where it found one itself.
const KNOWN_IS_SHORTEST: &str = "known solution proven shortest";

/// One row of the results table: the facts about a level, and what the solver
/// has managed on it (C# `ResultsRow`). Only `run` is recorded data; the rest
/// is derived from the corpus on every write.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResultsRow {
    /// The level's number in the hall of fame (1 to 81), 0 for a simplified
    /// copy or a level the hall of fame does not list.
    pub number: i32,
    pub name: String,
    /// The real level this row was hand-simplified from (docs/006), if any.
    pub derived_from: String,
    pub branch: String,
    /// Hall-of-fame move count (worldfame.lua), 0 if the level has none.
    pub best: i32,
    pub best_author: String,
    /// Length of the solution in legacy/solution, 0 if there is none.
    pub bundled: i32,
    pub width: i32,
    pub height: i32,
    /// Pushable models: everything but the fish and the fixed scenery.
    pub items: i32,
    pub run: Option<LevelResult>,
    /// Sort key: the hall of fame's number, with a simplified level following
    /// its source; levels it does not list follow in world-map order.
    pub order: i32,
    pub is_derived: bool,
}

/// The recorded runs by level name (C# `Dictionary<string, LevelResult>`).
pub type Runs = HashMap<String, LevelResult>;

/// solver/docs/ff1-results.csv (C# static class `ResultsFile`).
///
/// Merging keeps the best of each dimension independently: the shortest
/// solution, and separately the highest lower bound.
pub struct ResultsFile;

const HEADER: [&str; 22] = [
    "number",
    "name",
    "derivedFrom",
    "branch",
    "best",
    "bestAuthor",
    "bundled",
    "our",
    "width",
    "height",
    "items",
    "proven",
    "method",
    "source",
    "bound",
    "expanded",
    "stored",
    "seconds",
    "status",
    "recorded",
    "growth",
    "bytesPerState",
];

/// The separators a results file may use; anything else falls back to a comma.
const KNOWN_SEPARATORS: [char; 3] = [',', ';', '\t'];

impl ResultsFile {
    pub fn path_for(docs_dir: &Path) -> PathBuf {
        docs_dir.join("ff1-results.csv")
    }

    /// What the local Windows culture expects a CSV to be separated by - a
    /// semicolon in the Czech, German and French locales, a comma in the
    /// English ones (the setting Excel reads a CSV with).
    pub fn culture_separator() -> char {
        let separator = WindowsLocale::list_separator();
        let mut chars = separator.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if KNOWN_SEPARATORS.contains(&c) && c.len_utf16() == 1 => c,
            _ => ',',
        }
    }

    /// The separator an existing file uses, read from its header line, or
    /// `None` if there is no file yet (or it has no lines).
    pub fn detect_separator(path: &Path) -> io::Result<Option<char>> {
        if !path.is_file() {
            return Ok(None);
        }

        let text = read_text(path)?;
        let Some(header) = lines(&text).next() else {
            return Ok(None);
        };

        Ok(Some(KNOWN_SEPARATORS.into_iter().find(|&c| header.contains(c)).unwrap_or(',')))
    }

    /// Reads back the recorded runs. The derived columns are ignored: they are
    /// rebuilt from the corpus on write.
    pub fn load(docs_dir: &Path) -> io::Result<Runs> {
        let mut runs = Runs::new();
        let path = Self::path_for(docs_dir);
        if !path.is_file() {
            return Ok(runs);
        }

        let separator = Self::detect_separator(&path)?.unwrap_or(',');
        let text = read_text(&path)?;
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut first = true;

        for line in lines(&text) {
            if line.is_empty() {
                continue;
            }

            let fields = split_csv(line, separator);
            if first {
                first = false;
                for (i, field) in fields.into_iter().enumerate() {
                    index.insert(field, i);
                }

                continue;
            }

            let field = |name: &str| -> &str {
                match index.get(name) {
                    Some(&i) if i < fields.len() => &fields[i],
                    _ => "",
                }
            };

            let name = field("name");
            if name.is_empty() {
                continue;
            }

            // A row with no move count and no bound is a level we have never
            // searched - carried in the file for completeness, not a result.
            let moves = parse_int(field("our")).unwrap_or(0);
            let bound = parse_int(field("bound")).unwrap_or(0);
            if moves == 0 && bound == 0 && field("status").is_empty() {
                continue;
            }

            runs.insert(
                name.to_string(),
                LevelResult {
                    moves,
                    proven: matches!(field("proven"), "yes" | "true" | "1"),
                    method: field("method").to_string(),
                    source: field("source").to_string(),
                    bound,
                    expanded: parse_long(field("expanded")),
                    stored: parse_long(field("stored")),
                    seconds: parse_double(field("seconds")),
                    status: field("status").to_string(),
                    recorded: field("recorded").to_string(),
                    growth: parse_double(field("growth")),
                    bytes_per_state: parse_double(field("bytesPerState")),
                },
            );
        }

        Ok(runs)
    }

    /// Read-modify-write under an exclusive lock, then replace the file
    /// atomically. More than one solver process (C# or Rust) can be recording
    /// at once; the lock file is separate from the results so the atomic rename
    /// cannot pull the ground out from under a waiting process. Up to 100
    /// retries 50 ms apart on an I/O error (C# retries on `IOException`, which
    /// excludes access denied), then the error.
    pub fn update(corpus: &Corpus, mut mutate: impl FnMut(&mut Runs), separator: Option<char>) -> io::Result<()> {
        std::fs::create_dir_all(corpus.docs_dir())?;
        let lock_path = corpus.docs_dir().join(".results.lock");

        let mut attempt = 0;
        loop {
            let outcome = (|| -> io::Result<()> {
                let _guard = open_exclusive(&lock_path)?;
                let mut runs = Self::load(corpus.docs_dir())?;
                mutate(&mut runs);
                Self::save(corpus, &runs, separator)
            })();

            match outcome {
                Ok(()) => return Ok(()),
                Err(e) if attempt < 100 && e.kind() != io::ErrorKind::PermissionDenied => {
                    std::thread::sleep(Duration::from_millis(50)); // another process is mid-write
                    attempt += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// C# Program.cs `Record`: folds one run into the file under the lock.
    pub fn record(corpus: &Corpus, level: &str, run: LevelResult) -> io::Result<()> {
        Self::update(corpus, |runs| Self::merge(runs, level, run.clone()), None)
    }

    /// Writes the table. The separator sticks: an existing file keeps whatever
    /// it already uses; only a brand-new file follows the local culture, and
    /// `separator` (`results --rebuild --separator`) overrides both.
    pub fn save(corpus: &Corpus, runs: &Runs, separator: Option<char>) -> io::Result<()> {
        let path = Self::path_for(corpus.docs_dir());
        std::fs::create_dir_all(corpus.docs_dir())?;

        let sep = match separator {
            Some(sep) => sep,
            None => Self::detect_separator(&path)?.unwrap_or_else(Self::culture_separator),
        };

        let mut text = String::new();
        text.push_str(&HEADER.join(sep.encode_utf8(&mut [0; 4])));
        text.push('\n');
        let decimal = number_format(sep);
        let rows = Self::rows(corpus, runs)?;
        for row in &rows {
            write_row(&mut text, row, sep, decimal);
        }

        // Keep the previous table beside the new one.
        if path.is_file() {
            std::fs::copy(&path, with_suffix(&path, ".bak"))?;
        }

        // Write beside the real file and rename over it, so a reader (or a
        // crash) never sees a half-written record. With a BOM, for Excel.
        let temporary = with_suffix(&path, ".tmp");
        write_with_bom(&temporary, &text)?;

        if let Err(e) = std::fs::rename(&temporary, &path) {
            if e.kind() == io::ErrorKind::PermissionDenied {
                return Err(e);
            }

            // Overwhelmingly this means the CSV is open in Excel.
            return Err(io::Error::new(
                e.kind(),
                format!(
                    "could not write {} - it is probably open in another program (Excel locks CSVs while they are open). The new table has been left at {}.",
                    path.display(),
                    temporary.display()
                ),
            ));
        }

        // The formatted view of the same table (ff1-results.xlsx). Only after the
        // CSV is safely written, and never fatal: the CSV is the record.
        if let Some(warning) = ResultsWorkbook::try_write(&ResultsWorkbook::path_for(corpus.docs_dir()), &rows) {
            errln!("warning: {warning}");
        }

        Ok(())
    }

    /// Builds the full table: every level we have, whether or not it has been
    /// searched, in the hall of fame's order with a simplified level directly
    /// after the level it came from.
    pub fn rows(corpus: &Corpus, runs: &Runs) -> io::Result<Vec<ResultsRow>> {
        let mut names: HashSet<String> = runs.keys().cloned().collect();
        for entry in std::fs::read_dir(corpus.levels_dir())? {
            let path = entry?.path();
            let is_json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
            if !is_json || !path.is_file() {
                continue;
            }

            // Skips the export's index and the live view's picture file.
            if let Some(name) = path.file_stem().and_then(|s| s.to_str())
                && name != "index"
                && name != "images"
            {
                names.insert(name.to_string());
            }
        }

        let fame = corpus.hall_of_fame();
        let numbers = corpus.hall_of_fame_numbers();
        let map = corpus.world_map();
        let mut rows = Vec::with_capacity(names.len());
        for name in names {
            let facts = LevelFacts::of(corpus, &name);
            let basis = facts.source_level.clone().unwrap_or_else(|| name.clone());
            let (best, best_author) = fame.get(&basis).cloned().unwrap_or_default();
            let place = map.get(&basis);
            let number = numbers.get(&basis).copied();

            rows.push(ResultsRow {
                number: if facts.source_level.is_none() { number.unwrap_or(0) } else { 0 },
                derived_from: facts.source_level.clone().unwrap_or_default(),
                branch: place.map(|p| p.branch.clone()).unwrap_or_default(),
                best,
                best_author,
                bundled: corpus.try_read_solution(&basis).map_or(0, |b| b.encode_utf16().count() as i32),
                width: facts.width,
                height: facts.height,
                items: facts.items,
                run: runs.get(&name).cloned(),
                // Then levels only on the map, then the rest.
                order: number.or(place.map(|p| 1000 + p.order)).unwrap_or(i32::MAX),
                is_derived: facts.source_level.is_some(),
                name,
            });
        }

        rows.sort_by(|a, b| {
            a.order.cmp(&b.order).then(a.is_derived.cmp(&b.is_derived)).then_with(|| a.name.cmp(&b.name))
        });
        Ok(rows)
    }

    /// Folds one run into the record, keeping whatever was better.
    pub fn merge(runs: &mut Runs, level: &str, run: LevelResult) {
        let Some(existing) = runs.get_mut(level) else {
            runs.insert(level.to_string(), run);
            return;
        };

        // The shorter solution always wins; at equal length, the proven one
        // does. An equal result that measured its memory replaces one from
        // before bytes per state was recorded.
        let better = run.moves > 0
            && (existing.moves == 0
                || run.moves < existing.moves
                || (run.moves == existing.moves && run.proven && !existing.proven)
                || (run.moves == existing.moves
                    && run.proven == existing.proven
                    && run.bytes_per_state > 0.0
                    && existing.bytes_per_state <= 0.0)
                // A solution of our own says more than a proof about a known one.
                || (run.moves == existing.moves
                    && run.proven
                    && run.status == "solved"
                    && existing.method == LAYERS
                    && existing.status != "solved"));

        if better {
            let kept_bound = existing.bound.max(run.bound);
            *existing = run;
            existing.bound = kept_bound;
        } else if run.bound > existing.bound
            || (run.bound == existing.bound && existing.moves == 0 && run.growth > 0.0 && existing.growth <= 0.0)
        {
            // The same bound from a run that measured its growth is the more
            // informative attempt.
            existing.bound = run.bound;
            if existing.moves == 0 {
                // Still unsolved - keep the most informative failed attempt.
                existing.expanded = run.expanded;
                existing.stored = run.stored;
                existing.seconds = run.seconds;
                existing.status = run.status;
                // A layer search does not measure growth; A*'s still holds.
                if run.method != LAYERS {
                    existing.growth = run.growth;
                }

                existing.method = run.method;
                existing.source = run.source;
                existing.recorded = run.recorded;
                existing.bytes_per_state = run.bytes_per_state;
            }
        } else if existing.moves == 0 && existing.growth <= 0.0 && run.growth > 0.0 {
            // A run that fell just short of the recorded bound still measured
            // how the search grows there.
            existing.growth = run.growth;
            existing.bytes_per_state = run.bytes_per_state;
        }
    }
}

// --------------------------------------------------------------------- csv --

/// C# `NumberFormat(separator)`: the decimal point the decimal columns use - the
/// Windows one, unless it is not a single character, collides with the field
/// separator, or is already '.'.
fn number_format(separator: char) -> char {
    let point = WindowsLocale::decimal_separator();
    let mut chars = point.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c != separator && c.len_utf16() == 1 => c,
        _ => '.',
    }
}

fn with_decimal(text: String, decimal: char) -> String {
    if decimal == '.' { text } else { text.replace('.', decimal.encode_utf8(&mut [0; 4])) }
}

fn write_row(text: &mut String, row: &ResultsRow, separator: char, decimal: char) {
    let r = row.run.as_ref();
    let fields: [String; 22] = [
        number(row.number),
        row.name.clone(),
        row.derived_from.clone(),
        row.branch.clone(),
        number(row.best),
        row.best_author.clone(),
        number(row.bundled),
        number(r.map_or(0, |r| r.moves)),
        number(row.width),
        number(row.height),
        row.items.to_string(),
        r.map_or(String::new(), |r| if r.proven { "yes" } else { "no" }.to_string()),
        r.map_or(String::new(), |r| r.method.clone()),
        r.map_or(String::new(), |r| r.source.clone()),
        r.map_or(String::new(), |r| number(r.bound)),
        r.map_or(String::new(), |r| r.expanded.to_string()),
        r.map_or(String::new(), |r| r.stored.to_string()),
        r.map_or(String::new(), |r| with_decimal(fixed(r.seconds, 1), decimal)),
        r.map_or(String::new(), |r| r.status.clone()),
        r.map_or(String::new(), |r| r.recorded.clone()),
        match r {
            Some(r) if r.growth > 0.0 => with_decimal(custom(r.growth, 4, 4), decimal),
            _ => String::new(),
        },
        match r {
            Some(r) if r.bytes_per_state > 0.0 => with_decimal(custom(r.bytes_per_state, 1, 1), decimal),
            _ => String::new(),
        },
    ];

    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            text.push(separator);
        }

        text.push_str(&escape(field, separator));
    }

    text.push('\n');
}

/// Zero means "not applicable" everywhere in this table, so it reads as blank.
fn number(value: i32) -> String {
    if value == 0 { String::new() } else { value.to_string() }
}

fn escape(field: &str, separator: char) -> String {
    if !field.contains(separator) && !field.contains(['"', '\n', '\r']) {
        field.to_string()
    } else {
        format!("\"{}\"", field.replace('"', "\"\""))
    }
}

fn split_csv(line: &str, separator: char) -> Vec<String> {
    let mut fields = Vec::with_capacity(HEADER.len());
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if quoted {
            if c != '"' {
                current.push(c);
            } else if chars.peek() == Some(&'"') {
                current.push('"');
                chars.next();
            } else {
                quoted = false;
            }
        } else if c == '"' {
            quoted = true;
        } else if c == separator {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }

    fields.push(current);
    fields
}

/// C# `long.TryParse(text, NumberStyles.Integer, Invariant, out v) ? v : 0`.
fn parse_long(text: &str) -> i64 {
    crate::cli::parse_long(text).unwrap_or(0)
}

/// Reads a decimal written by any locale: the field has already been split
/// off, so a decimal comma can be swapped for a point unambiguously.
fn parse_double(text: &str) -> f64 {
    parse_float(text).or_else(|| parse_float(&text.replace(',', "."))).unwrap_or(0.0)
}

/// C# `double.TryParse(text, NumberStyles.Float, Invariant)` for the numbers
/// these files hold (surrounding whitespace, sign, decimals, exponent).
pub(crate) fn parse_float(text: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')) {
        return None;
    }

    t.parse().ok()
}

// ------------------------------------------------------------------- files --

/// A file's text as C# `File.ReadLines` decodes it: UTF-8, a BOM dropped.
pub(crate) fn read_text(path: &Path) -> io::Result<String> {
    let bytes = std::fs::read(path)?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// C# `File.ReadLines` line splitting: `\r\n`, `\n` or `\r` ends a line, and
/// a final line break does not start another (empty) line.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }

        match rest.find(['\r', '\n']) {
            None => Some(std::mem::take(&mut rest)),
            Some(i) => {
                let line = &rest[..i];
                let skip = if rest[i..].starts_with("\r\n") { 2 } else { 1 };
                rest = &rest[i + skip..];
                Some(line)
            }
        }
    })
}

/// C# `File.WriteAllText(path, text, new UTF8Encoding(true))`.
pub(crate) fn write_with_bom(path: &Path, text: &str) -> io::Result<()> {
    let mut bytes = Vec::with_capacity(text.len() + 3);
    bytes.extend_from_slice(b"\xEF\xBB\xBF");
    bytes.extend_from_slice(text.as_bytes());
    std::fs::write(path, bytes)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// C# `new FileStream(path, FileMode.OpenOrCreate, FileAccess.ReadWrite,
/// FileShare.None)`: share mode 0 on Windows (any second open, by .NET or by
/// this, fails with a sharing violation), an exclusive non-blocking `flock`
/// elsewhere (what .NET does for `FileShare.None` on Unix). Held until dropped.
fn open_exclusive(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        options.share_mode(0);
        options.open(path).map_err(|e| {
            if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) {
                // .NET's IOException text, so a give-up reads as in C#.
                io::Error::new(
                    e.kind(),
                    format!(
                        "The process cannot access the file '{}' because it is being used by another process.",
                        path.display()
                    ),
                )
            } else {
                e
            }
        })
    }

    #[cfg(not(windows))]
    {
        let file = options.open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("{} is locked by another process", path.display()),
            )),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }
}

// ------------------------------------------------------------------- facts --

/// The facts a level's own JSON carries, cached for the process (C#
/// `LevelFacts`; cached by level file path here, by name in C#).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelFacts {
    pub width: i32,
    pub height: i32,
    pub items: i32,
    pub source_level: Option<String>,
}

impl LevelFacts {
    pub fn of(corpus: &Corpus, name: &str) -> LevelFacts {
        static CACHE: OnceLock<Mutex<HashMap<PathBuf, LevelFacts>>> = OnceLock::new();
        let path = corpus.level_path(name);
        let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = cache.get(&path) {
            return cached.clone();
        }

        let facts = match LevelLoader::load_file(&path) {
            // "Items" is what a solver has to think about: not the fish, and
            // not fixed scenery (the room shape itself included).
            Ok(json) => LevelFacts {
                width: json.width,
                height: json.height,
                items: json.models.iter().filter(|m| !m.kind.starts_with("fish_") && m.kind != "item_fixed").count()
                    as i32,
                source_level: json.source_level,
            },
            // A recorded level whose JSON has since been removed or renamed
            // still deserves its row - the run happened.
            Err(_) => LevelFacts { width: 0, height: 0, items: 0, source_level: None },
        };

        cache.insert(path, facts.clone());
        facts
    }
}

// -------------------------------------------------------------------- date --

/// C# `DateTime.UtcNow.ToString("yyyy-MM-dd")`.
pub fn today_utc() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (y, m, d) = civil_from_days(seconds.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 to a proleptic Gregorian date (H. Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_797), (2026, 12, 10));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(today_utc().len(), 10);
    }

    #[test]
    fn line_splitting_follows_read_lines() {
        assert_eq!(lines("a\r\nb\nc\rd").collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        assert_eq!(lines("a\n").collect::<Vec<_>>(), ["a"]);
        assert_eq!(lines("\n").collect::<Vec<_>>(), [""]);
        assert_eq!(lines("a\n\nb\n").collect::<Vec<_>>(), ["a", "", "b"]);
        assert_eq!(lines("").count(), 0);
    }

    #[test]
    fn csv_fields() {
        assert_eq!(split_csv("a;\"b;\"\"c\"\"\";;d", ';'), ["a", "b;\"c\"", "", "d"]);
        assert_eq!(escape("solved, \"eventually\"", ','), "\"solved, \"\"eventually\"\"\"");
        assert_eq!(escape("plain", ','), "plain");
        assert_eq!(parse_double("171,6"), 171.6);
        assert_eq!(parse_double(" 1.5 "), 1.5);
        assert_eq!(parse_double(""), 0.0);
        assert_eq!(parse_double("x"), 0.0);
    }
}
