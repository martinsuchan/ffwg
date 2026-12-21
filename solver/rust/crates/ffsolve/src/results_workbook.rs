//! Port of `ResultsWorkbook.cs`: the results table as an Excel workbook beside
//! ff1-results.csv. Typed cells (counts as numbers with thousands separators, the
//! recorded date as a real date), a bold header row that stays frozen while
//! scrolling, an AutoFilter on every column, and column widths fitted to the
//! content.
//!
//! Official levels only, those on the world map, numbered as in the hall of
//! fame ("#"): hand-simplified copies and
//! custom rooms stay in the CSV. An "our" cell is green where we hold the best
//! known solution (as short as the hall of fame's or shorter), a "bundled"
//! cell where the archive's solution already is. "bound %" is the proven
//! lower bound as a share of the shortest known solution. "time" and "memory"
//! are what a solved level took (green where proven), or, marked `~`,
//! [`ResultsEstimate`]'s extrapolation.
//!
//! The CSV stays the record; this file is a view of it, rewritten on every
//! save, so editing it changes nothing.

use std::path::{Path, PathBuf};

use crate::results_estimate::ResultsEstimate;
use crate::results_file::ResultsRow;
use crate::sheet_writer::{self, Kind, Table, Value, date_serial};

/// C# static class `ResultsWorkbook`.
pub struct ResultsWorkbook;

const COLUMNS: &[(&str, Kind)] = &[
    ("#", Kind::Integer),
    ("name", Kind::Text),
    ("branch", Kind::Text),
    ("best", Kind::Integer),
    ("bundled", Kind::Integer),
    ("our", Kind::Integer),
    ("width", Kind::Integer),
    ("height", Kind::Integer),
    ("items", Kind::Integer),
    ("proven", Kind::Text),
    ("bound", Kind::Integer),
    ("bound %", Kind::Percent),
    ("expanded", Kind::Integer),
    ("stored", Kind::Integer),
    ("time", Kind::Text),
    ("memory", Kind::Text),
    ("status", Kind::Text),
    ("recorded", Kind::Date),
];

const BUNDLED_COLUMN: usize = 4;
const OUR_COLUMN: usize = 5;
const TIME_COLUMN: usize = 14;
const MEMORY_COLUMN: usize = 15;

impl ResultsWorkbook {
    pub fn path_for(docs_dir: &Path) -> PathBuf {
        docs_dir.join("ff1-results.xlsx")
    }

    /// Writes the workbook atomically. Never fails: a copy left open in Excel
    /// must not cost a search its recorded result. Returns a warning to print
    /// instead, or `None`.
    pub fn try_write(path: &Path, rows: &[ResultsRow]) -> Option<String> {
        sheet_writer::try_write(path, &[table(rows)])
    }

    /// The workbook's bytes.
    pub fn write(rows: &[ResultsRow]) -> Vec<u8> {
        sheet_writer::write(&[table(rows)])
    }

    /// A level of the game itself: on the world map, and not a hand-simplified copy.
    pub fn is_official(row: &ResultsRow) -> bool {
        !row.is_derived && row.order != i32::MAX
    }

    /// Whether our solution is the best known one: as short as the hall of fame's, or shorter.
    pub fn holds_best(row: &ResultsRow) -> bool {
        row.run.as_ref().is_some_and(|run| run.moves > 0 && row.best > 0 && run.moves <= row.best)
    }

    /// Whether the bundled solution is already as short as the hall of fame's, or shorter.
    pub fn bundled_is_best(row: &ResultsRow) -> bool {
        row.bundled > 0 && row.best > 0 && row.bundled <= row.best
    }
}

fn table(all_rows: &[ResultsRow]) -> Table<'_> {
    let rows: Vec<&ResultsRow> = all_rows.iter().filter(|r| ResultsWorkbook::is_official(r)).collect();
    let values = rows.iter().map(|row| values(row)).collect();
    Table {
        name: "results",
        columns: COLUMNS,
        values,
        green: Box::new(move |r, c| {
            let row = rows[r];
            (c == OUR_COLUMN && ResultsWorkbook::holds_best(row))
                || (c == BUNDLED_COLUMN && ResultsWorkbook::bundled_is_best(row))
                || ((c == TIME_COLUMN || c == MEMORY_COLUMN) && row.run.as_ref().is_some_and(|run| run.proven))
        }),
    }
}

/// One row's cell values in column order; `None` for a blank cell.
fn values(row: &ResultsRow) -> Vec<Option<Value>> {
    let r = row.run.as_ref();
    vec![
        count(row.number),
        Some(row.name.as_str().into()),
        text(&row.branch),
        count(row.best),
        count(row.bundled),
        count(r.map_or(0, |r| r.moves)),
        count(row.width),
        count(row.height),
        // Items is a real count where 0 is meaningful, as in the CSV.
        Some(row.items.into()),
        r.map(|r| (if r.proven { "yes" } else { "no" }).into()),
        r.and_then(|r| count(r.bound)),
        bound_share(row),
        r.map(|r| r.expanded.into()),
        r.map(|r| r.stored.into()),
        ResultsEstimate::time_cell(row).map(Value::Text),
        ResultsEstimate::memory_cell(row).map(Value::Text),
        r.and_then(|r| text(&r.status)),
        r.and_then(|r| date_serial(&r.recorded)).map(Value::Float),
    ]
}

/// How far the proven lower bound has got towards the shortest known
/// solution: 100 % means that solution is proven optimal. Unlike the bare
/// bound it compares across levels.
fn bound_share(row: &ResultsRow) -> Option<Value> {
    let run = row.run.as_ref().filter(|run| run.bound > 0)?;
    let shortest = ResultsEstimate::target(row);
    (shortest > 0).then(|| Value::Float(f64::from(run.bound) / f64::from(shortest)))
}

fn text(value: &str) -> Option<Value> {
    (!value.is_empty()).then(|| value.into())
}

/// Zero means "not applicable" in this table, so it stays blank.
fn count(value: i32) -> Option<Value> {
    (value != 0).then(|| value.into())
}
