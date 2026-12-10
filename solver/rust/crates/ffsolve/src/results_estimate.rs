//! Port of `ResultsEstimate.cs`: the estimates behind results.xlsx's "time"
//! and "memory" columns (solver/docs/042) - what an unsolved level's A* would
//! take to reach f = its shortest known solution.
//!
//! The run recorded how fast its expansions grew per +1 of f near its end
//! ([`LevelResult::growth`](crate::results_file::LevelResult)). The estimate
//! carries that growth from the recorded bound to the target:
//! `ratio = growth^(target - bound)`; memory is `stored x ratio x bytes per
//! state`, time is `seconds x ratio`. Orders of magnitude, not schedules.
//!
//! The Rust port writes no workbook; this is kept so the figures stay
//! available (and tested) where the CLI wants them.

use crate::format::{cs_round, custom};
use crate::results_file::ResultsRow;

/// C# static class `ResultsEstimate`.
pub struct ResultsEstimate;

const KIB: f64 = 1024.0;

impl ResultsEstimate {
    /// The shortest known solution: hall of fame, bundled or ours, whichever is
    /// shortest; 0 if none.
    pub fn target(row: &ResultsRow) -> i32 {
        [row.best, row.bundled, row.run.as_ref().map_or(0, |r| r.moves)]
            .into_iter()
            .filter(|&m| m > 0)
            .min()
            .unwrap_or(0)
    }

    /// The estimate `(seconds, bytes)`, or `None` where there is none: proven,
    /// no growth recorded, or the bound already at the target.
    pub fn for_row(row: &ResultsRow) -> Option<(f64, f64)> {
        let run = row.run.as_ref()?;
        if run.proven || run.growth <= 1.0 || run.bytes_per_state <= 0.0 || run.stored <= 0 || run.seconds <= 0.0 {
            return None;
        }

        let target = Self::target(row);
        if target <= run.bound {
            return None;
        }

        let ratio = run.growth.powf(f64::from(target - run.bound));
        Some((run.seconds * ratio, run.stored as f64 * ratio * run.bytes_per_state))
    }

    /// results.xlsx's "time": what A* took where it found a solution, else the
    /// estimate marked `~`, else `None`.
    pub fn time_cell(row: &ResultsRow) -> Option<String> {
        match &row.run {
            Some(solved) if solved.moves > 0 && solved.seconds > 0.0 => Some(Self::time(solved.seconds)),
            _ => Self::for_row(row).map(|(seconds, _)| format!("~{}", Self::time(seconds))),
        }
    }

    /// results.xlsx's "memory": what the solving run held (stored states x its
    /// bytes per state), else the estimate marked `~`, else `None`. A solved
    /// run from before bytes per state was recorded has none.
    pub fn memory_cell(row: &ResultsRow) -> Option<String> {
        match &row.run {
            Some(solved) if solved.moves > 0 => (solved.bytes_per_state > 0.0 && solved.stored > 0)
                .then(|| Self::memory(solved.stored as f64 * solved.bytes_per_state)),
            _ => Self::for_row(row).map(|(_, bytes)| format!("~{}", Self::memory(bytes))),
        }
    }

    /// Bytes as `850 MB`, `5.2 GB`, `58 GB`, `1.4 TB`, or `> 1 PB`.
    pub fn memory(bytes: f64) -> String {
        let mb = bytes / (KIB * KIB);
        let gb = mb / KIB;
        let tb = gb / KIB;
        if bytes.is_nan() || tb >= KIB {
            "> 1 PB".to_string()
        } else if tb >= 1.0 {
            format!("{} TB", fixed(tb))
        } else if gb >= 1.0 {
            format!("{} GB", fixed(gb))
        } else {
            format!("{} MB", custom(cs_round(mb, 0).max(1.0), 0, 0))
        }
    }

    /// Seconds as `0.4 s`, `45 s`, `5.2 min`, `40 min`, `5.2 h`, `3.1 days`,
    /// `12 years`, or `> 100 years`.
    pub fn time(seconds: f64) -> String {
        let minutes = seconds / 60.0;
        let hours = minutes / 60.0;
        let days = hours / 24.0;
        let years = days / 365.25;
        if seconds.is_nan() || years >= 100.0 {
            "> 100 years".to_string()
        } else if days >= 365.25 {
            format!("{} years", fixed(years))
        } else if hours >= 48.0 {
            format!("{} days", fixed(days))
        } else if minutes >= 60.0 {
            format!("{} h", fixed(hours))
        } else if minutes >= 1.0 {
            format!("{} min", fixed(minutes))
        } else {
            format!("{} s", fixed(seconds))
        }
    }
}

/// One decimal below 10, whole numbers above: `5.2`, `58`.
fn fixed(value: f64) -> String {
    if value < 10.0 { custom(value, 1, 1) } else { custom(value, 0, 0) }
}
