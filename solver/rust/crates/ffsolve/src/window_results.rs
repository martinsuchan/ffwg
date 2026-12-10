//! Port of `WindowResults.cs` (the CSV half): solver/docs/window-results.csv,
//! what the window optimiser has done on each level, kept apart from
//! results.csv. One row per level, window, stride and bound ("heuristic"),
//! replaced when that round is run again.
//!
//! Same format as C# (`;`, invariant numbers, BOM, LF), so both tools read and
//! write the one file. As in C#, the file is rewritten in place with no lock.
//! Not ported: window-results.xlsx (the "levels" and "rounds" sheets); a save
//! returns, once per process, a warning saying so, where C# returns the
//! workbook's warning.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ff_physics::Corpus;

use crate::cli::{parse_int, parse_long};
use crate::format::custom;
use crate::results_file::{lines, parse_float, read_text, write_with_bom};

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

/// What a save returns instead of the workbook's warning (once per process).
pub const XLSX_NOTE: &str = "window-results.xlsx not updated: run \"ffsolve results --rebuild\" (C#) to refresh it";

static XLSX_NOTED: AtomicBool = AtomicBool::new(false);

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

    /// Adds or replaces the rounds (by level, window, stride and bound), then
    /// rewrites the CSV. Returns a warning to print (C#: `warning: {it}` on
    /// stderr): the workbook note, the first time in a process.
    pub fn record(corpus: &Corpus, rounds: impl IntoIterator<Item = WindowRound>) -> io::Result<Option<String>> {
        Self::record_in(corpus.docs_dir(), rounds)
    }

    /// [`WindowResults::record`] into a given docs directory (C#'s
    /// `Record(docsDir, facts, rounds)`; the facts only fed the workbook).
    pub fn record_in(docs_dir: &Path, rounds: impl IntoIterator<Item = WindowRound>) -> io::Result<Option<String>> {
        let mut rows = Self::load(docs_dir)?;
        for round in rounds {
            rows.retain(|r| r.key() != round.key());
            rows.push(round);
        }

        Self::save(docs_dir, &mut rows)
    }

    /// Rewrites the file from itself (C# rewrites the workbook from the CSV);
    /// `None` if there is no CSV.
    pub fn rebuild(corpus: &Corpus) -> io::Result<Option<String>> {
        let docs = corpus.docs_dir();
        if !Self::csv_path(docs).is_file() {
            return Ok(None);
        }

        let mut rows = Self::load(docs)?;
        Self::save(docs, &mut rows)
    }

    /// Sorts the rows (level, window, stride, heuristic) and writes the CSV.
    pub fn save(docs_dir: &Path, rows: &mut [WindowRound]) -> io::Result<Option<String>> {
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

        // With a BOM, as results.csv, so Excel opens it as UTF-8.
        write_with_bom(&Self::csv_path(docs_dir), &csv)?;
        Ok((!XLSX_NOTED.swap(true, Ordering::Relaxed)).then(|| XLSX_NOTE.to_string()))
    }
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
