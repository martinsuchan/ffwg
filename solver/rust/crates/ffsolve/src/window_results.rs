//! Port of `WindowResults.cs`: solver/docs/window-results.csv and its workbook,
//! what the window optimiser has done on each level, kept apart from
//! ff1-results.csv. One row per level, window, stride and bound ("heuristic"),
//! replaced when that round is run again.
//!
//! Same format as C# (`;`, invariant numbers, BOM, LF), so both tools read and
//! write the one file. As in C#, the file is rewritten in place with no lock.
//! Every save also rewrites window-results.xlsx, a view of the CSV with a
//! "levels" sheet (how far each level has got) and a "rounds" sheet (every
//! round); a save returns the workbook's warning, if it could not be written.

use std::io;
use std::path::{Path, PathBuf};

use ff_physics::Corpus;

use crate::cli::{parse_int, parse_long};
use crate::format::{cs_round, custom};
use crate::results_file::{lines, parse_float, read_text, write_with_bom};
use crate::sheet_writer::{self, Kind, Table, Value, date_serial};

/// One round of the window optimiser on one level: every window of one size,
/// stride and bound (C# record `WindowRound`). A row of window-results.csv.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowRound {
    pub level: String,
    pub window: i32,
    pub stride: i32,
    pub heuristic: String,
    pub from: i32,
    pub to: i32,
    pub windows: i32,
    pub ruled_out: i32,
    pub shortcuts: i32,
    pub limited: Option<i32>,
    pub not_searched: i32,
    /// The longest stretch of moves the round proved has no shortcut anywhere
    /// in the solution: window - stride + 1. Set only when every window was
    /// searched and none stopped at a limit.
    pub covered: Option<i32>,
    pub node_limit: Option<i64>,
    pub window_seconds: Option<i32>,
    pub window_memory_gb: Option<f64>,
    pub nodes: i64,
    pub seconds: f64,
    pub note: String,
    pub recorded: String,
}

impl WindowRound {
    /// The C# positional constructor, in its parameter order.
    pub fn new(
        level: impl Into<String>,
        window: i32,
        stride: i32,
        heuristic: impl Into<String>,
        from: i32,
        to: i32,
        windows: i32,
        ruled_out: i32,
        shortcuts: i32,
        limited: Option<i32>,
        not_searched: i32,
        covered: Option<i32>,
        node_limit: Option<i64>,
        window_seconds: Option<i32>,
        window_memory_gb: Option<f64>,
        nodes: i64,
        seconds: f64,
        note: impl Into<String>,
        recorded: impl Into<String>,
    ) -> WindowRound {
        WindowRound {
            level: level.into(),
            window,
            stride,
            heuristic: heuristic.into(),
            from,
            to,
            windows,
            ruled_out,
            shortcuts,
            limited,
            not_searched,
            covered,
            node_limit,
            window_seconds,
            window_memory_gb,
            nodes,
            seconds,
            note: note.into(),
            recorded: recorded.into(),
        }
    }

    /// C# `Key`: (level, window, stride, heuristic).
    pub fn key(&self) -> (&str, i32, i32, &str) {
        (&self.level, self.window, self.stride, &self.heuristic)
    }

    /// An `improve --deep` run rather than a round: stride 0, window = its
    /// largest window. It covers no stretch of the whole solution.
    pub fn is_deep(&self) -> bool {
        self.stride == 0
    }
}

/// C# static class `WindowResults`.
pub struct WindowResults;

const HEADER: &str = "level;window;stride;heuristic;from;to;windows;ruledOut;shortcuts;limited;notSearched;covered;nodeLimit;windowSeconds;windowMemoryGb;nodes;seconds;note;recorded";

/// A level's hall-of-fame length and bundled length, 0 if unknown (C#
/// delegate `LevelFacts`): the levels sheet compares against them.
pub type LevelFacts<'a> = &'a dyn Fn(&str) -> (i32, i32);

impl WindowResults {
    pub fn csv_path(docs_dir: &Path) -> PathBuf {
        docs_dir.join("window-results.csv")
    }

    pub fn xlsx_path(docs_dir: &Path) -> PathBuf {
        docs_dir.join("window-results.xlsx")
    }

    /// The recorded rounds, in file order; empty if there is no file. A row
    /// with fewer than 19 fields is skipped; a hand-written note holding `;`
    /// is joined back with `,`. A malformed number is an `InvalidData` error
    /// (C# throws `FormatException`).
    pub fn load(docs_dir: &Path) -> io::Result<Vec<WindowRound>> {
        let path = Self::csv_path(docs_dir);
        let mut rows = Vec::new();
        if !path.is_file() {
            return Ok(rows);
        }

        let text = read_text(&path)?;
        for line in lines(&text).skip(1) {
            let mut f: Vec<String> = line.split(';').map(str::to_string).collect();
            if f.len() < 19 {
                continue;
            }

            if f.len() > 19 {
                let last = f.pop().unwrap();
                let note = f[17..].join(",");
                f.truncate(17);
                f.push(note);
                f.push(last);
            }

            rows.push(WindowRound {
                level: f[0].clone(),
                window: int(&f[1])?,
                stride: int(&f[2])?,
                heuristic: f[3].clone(),
                from: int(&f[4])?,
                to: int(&f[5])?,
                windows: int(&f[6])?,
                ruled_out: int(&f[7])?,
                shortcuts: int(&f[8])?,
                limited: optional(&f[9], int)?,
                not_searched: int(&f[10])?,
                covered: optional(&f[11], int)?,
                node_limit: optional(&f[12], long)?,
                window_seconds: optional(&f[13], int)?,
                window_memory_gb: optional(&f[14], double)?,
                nodes: long(&f[15])?,
                seconds: double(&f[16])?,
                note: f[17].clone(),
                recorded: f[18].clone(),
            });
        }

        Ok(rows)
    }

    /// C# `FactsOf`: the hall of fame's length and the bundled solution's.
    pub fn facts_of(corpus: &Corpus) -> impl Fn(&str) -> (i32, i32) + '_ {
        move |level| {
            (
                corpus.hall_of_fame().get(level).map_or(0, |fame| fame.0),
                corpus.try_read_solution(level).map_or(0, |moves| moves.encode_utf16().count() as i32),
            )
        }
    }

    /// Adds or replaces the rounds (by level, window, stride and bound), then
    /// rewrites the CSV and the workbook. Returns the workbook's warning to
    /// print (C#: `warning: {it}` on stderr), or `None`.
    pub fn record(corpus: &Corpus, rounds: impl IntoIterator<Item = WindowRound>) -> io::Result<Option<String>> {
        Self::record_in(corpus.docs_dir(), &Self::facts_of(corpus), rounds)
    }

    /// [`WindowResults::record`] into a given docs directory (C#'s
    /// `Record(docsDir, facts, rounds)`).
    pub fn record_in(
        docs_dir: &Path,
        facts: LevelFacts,
        rounds: impl IntoIterator<Item = WindowRound>,
    ) -> io::Result<Option<String>> {
        let mut rows = Self::load(docs_dir)?;
        for round in rounds {
            rows.retain(|r| r.key() != round.key());
            rows.push(round);
        }

        Self::save(docs_dir, facts, &mut rows)
    }

    /// Rewrites the file and the workbook from the CSV (after the hall of
    /// fame or a solution changed); `None` if there is no CSV.
    pub fn rebuild(corpus: &Corpus) -> io::Result<Option<String>> {
        let docs = corpus.docs_dir();
        if !Self::csv_path(docs).is_file() {
            return Ok(None);
        }

        let mut rows = Self::load(docs)?;
        Self::save(docs, &Self::facts_of(corpus), &mut rows)
    }

    /// Sorts the rows (level, window, stride, heuristic), writes the CSV, then
    /// the workbook; returns the workbook's warning, or `None`.
    pub fn save(docs_dir: &Path, facts: LevelFacts, rows: &mut [WindowRound]) -> io::Result<Option<String>> {
        // C#'s List.Sort is unstable, but rows are unique by this key once
        // recorded; a hand-edited file with duplicate keys keeps file order here.
        rows.sort_by(|a, b| {
            a.level
                .cmp(&b.level)
                .then(a.window.cmp(&b.window))
                .then(a.stride.cmp(&b.stride))
                .then_with(|| a.heuristic.cmp(&b.heuristic))
        });

        let mut csv = String::new();
        csv.push_str(HEADER);
        csv.push('\n');
        for r in rows.iter() {
            let fields = [
                r.level.clone(),
                r.window.to_string(),
                r.stride.to_string(),
                r.heuristic.clone(),
                r.from.to_string(),
                r.to.to_string(),
                r.windows.to_string(),
                r.ruled_out.to_string(),
                r.shortcuts.to_string(),
                n(r.limited),
                r.not_searched.to_string(),
                n(r.covered),
                n(r.node_limit),
                n(r.window_seconds),
                r.window_memory_gb.map_or(String::new(), |gb| custom(gb, 0, 2)),
                r.nodes.to_string(),
                custom(r.seconds, 1, 1),
                r.note.replace(';', ","),
                r.recorded.clone(),
            ];
            csv.push_str(&fields.join(";"));
            csv.push('\n');
        }

        // With a BOM, as ff1-results.csv, so Excel opens it as UTF-8.
        write_with_bom(&Self::csv_path(docs_dir), &csv)?;
        Ok(sheet_writer::try_write(&Self::xlsx_path(docs_dir), &[levels_table(facts, rows), rounds_table(rows)]))
    }
}

// --------------------------------------------------------------- workbook --

const LEVEL_COLUMNS: &[(&str, Kind)] = &[
    ("level", Kind::Text),
    ("best", Kind::Integer),
    ("bundled", Kind::Integer),
    ("now", Kind::Integer),
    ("covered", Kind::Integer),
    ("complete up to", Kind::Integer),
    ("largest window", Kind::Integer),
    ("stride", Kind::Integer),
    ("limited there", Kind::Integer),
    ("bound", Kind::Text),
    ("rounds", Kind::Integer),
    ("nodes", Kind::Integer),
    ("seconds", Kind::Decimal),
    ("recorded", Kind::Date),
];

const NOW_COLUMN: usize = 3;

/// One row per level: how short it now is (the best round, or the solution in
/// legacy/solution if shorter); "covered", the longest stretch proven to hold
/// no shortcut; "complete up to", the largest window whose round searched
/// every window; and the largest window tried, with how many of its windows
/// stopped at a limit. `rows` are sorted by level (as [`WindowResults::save`]
/// leaves them).
fn levels_table<'a>(facts: LevelFacts, rows: &[WindowRound]) -> Table<'a> {
    let mut values = Vec::new();
    let mut green = Vec::new();
    for group in rows.chunk_by(|a, b| a.level == b.level) {
        let level = group[0].level.as_str();
        let (best, bundled) = facts(level);
        let shortest_round = group.iter().map(|r| r.to).min().unwrap_or(0);
        let now = if bundled > 0 { bundled.min(shortest_round) } else { shortest_round };
        // A deep run (stride 0) searched only the sites, so it proves nothing
        // about the whole solution: it counts for "now", rounds, nodes and
        // seconds, not for how far the level is covered.
        let whole: Vec<&WindowRound> = group.iter().filter(|r| !r.is_deep()).collect();
        let complete = whole.iter().filter(|r| r.not_searched == 0).map(|r| r.window).max();
        let candidates: Vec<&WindowRound> = if whole.is_empty() { group.iter().collect() } else { whole.clone() };
        // OrderByDescending(window).ThenByDescending(recorded).First(): the
        // first of the largest, as LINQ's stable sort keeps it.
        let largest = candidates
            .iter()
            .copied()
            .reduce(|best, r| if (r.window, &r.recorded) > (best.window, &best.recorded) { r } else { best })
            .unwrap_or(&group[0]);
        let covered = whole.iter().filter_map(|r| r.covered).max();
        let seconds: f64 = group.iter().map(|r| r.seconds).sum();
        let recorded = group.iter().map(|r| r.recorded.as_str()).max().unwrap_or("");
        values.push(vec![
            Some(level.into()),
            nz(best),
            nz(bundled),
            Some(now.into()),
            covered.map(Value::from),
            complete.map(Value::from),
            Some(largest.window.into()),
            Some(largest.stride.into()),
            largest.limited.map(Value::from),
            Some(largest.heuristic.as_str().into()),
            Some((group.len() as i32).into()),
            Some(group.iter().map(|r| r.nodes).sum::<i64>().into()),
            Some(cs_round(seconds, 1).into()),
            date_serial(recorded).map(Value::Float),
        ]);
        green.push(best > 0 && now <= best);
    }

    Table { name: "levels", columns: LEVEL_COLUMNS, values, green: Box::new(move |r, c| c == NOW_COLUMN && green[r]) }
}

const ROUND_COLUMNS: &[(&str, Kind)] = &[
    ("level", Kind::Text),
    ("window", Kind::Integer),
    ("stride", Kind::Integer),
    ("bound", Kind::Text),
    ("from", Kind::Integer),
    ("to", Kind::Integer),
    ("windows", Kind::Integer),
    ("ruled out", Kind::Integer),
    ("shortcuts", Kind::Integer),
    ("limited", Kind::Integer),
    ("not searched", Kind::Integer),
    ("covered", Kind::Integer),
    ("node limit", Kind::Integer),
    ("window s", Kind::Integer),
    ("window GB", Kind::Decimal),
    ("nodes", Kind::Integer),
    ("seconds", Kind::Decimal),
    ("note", Kind::Text),
    ("recorded", Kind::Date),
];

const TO_COLUMN: usize = 5;

fn rounds_table<'a>(rows: &[WindowRound]) -> Table<'a> {
    let values = rows
        .iter()
        .map(|r| {
            vec![
                Some(r.level.as_str().into()),
                Some(r.window.into()),
                Some(r.stride.into()),
                Some(r.heuristic.as_str().into()),
                Some(r.from.into()),
                Some(r.to.into()),
                Some(r.windows.into()),
                Some(r.ruled_out.into()),
                Some(r.shortcuts.into()),
                r.limited.map(Value::from),
                Some(r.not_searched.into()),
                r.covered.map(Value::from),
                r.node_limit.map(Value::from),
                r.window_seconds.map(Value::from),
                r.window_memory_gb.map(Value::from),
                Some(r.nodes.into()),
                Some(r.seconds.into()),
                (!r.note.is_empty()).then(|| r.note.as_str().into()),
                date_serial(&r.recorded).map(Value::Float),
            ]
        })
        .collect();

    // Green: the round shortened the solution.
    let shortened: Vec<bool> = rows.iter().map(|r| r.to < r.from).collect();
    Table {
        name: "rounds",
        columns: ROUND_COLUMNS,
        values,
        green: Box::new(move |r, c| c == TO_COLUMN && shortened[r]),
    }
}

fn nz(value: i32) -> Option<Value> {
    (value != 0).then(|| value.into())
}

fn n<T: ToString>(value: Option<T>) -> String {
    value.map_or(String::new(), |v| v.to_string())
}

fn invalid(text: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("The input string '{text}' was not in a correct format (window-results.csv)."),
    )
}

fn int(text: &str) -> io::Result<i32> {
    parse_int(text).ok_or_else(|| invalid(text))
}

fn long(text: &str) -> io::Result<i64> {
    parse_long(text).ok_or_else(|| invalid(text))
}

fn double(text: &str) -> io::Result<f64> {
    parse_float(text).ok_or_else(|| invalid(text))
}

fn optional<T>(text: &str, parse: fn(&str) -> io::Result<T>) -> io::Result<Option<T>> {
    if text.is_empty() { Ok(None) } else { parse(text).map(Some) }
}
