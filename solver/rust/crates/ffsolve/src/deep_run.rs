//! Port of `DeepRun.cs`: the bookkeeping of `improve --deep` (solver/docs/032)
//! that is not the search: the windows that hit a per-window limit, and the
//! manual `--sites` and how they follow the solution through splices.
//!
//! A blocked window is kept by its two rooms (the first two parts of its id,
//! `startKey|endKey|length`), not by its indices, so it stays blocked when a
//! splice before it moves it along the solution. A window that contains it
//! would need at least as much memory, time or nodes, so `SiteScheduler` starts
//! no such window: that is how one site stops growing while the others go on.
//!
//! Thread-safe: the workers report limits concurrently.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Mutex;

use ff_search::solution_diff::DiffSite;
use ff_search::window_optimizer::BlockedTest;

/// C# `DeepRun`.
#[derive(Debug, Default)]
pub struct DeepRun {
    // A HashSet as in C#; ContainsBlocked's answer does not depend on its order.
    blocked: Mutex<HashSet<(String, String)>>,
}

/// C# `FormatException` out of [`DeepRun::parse_sites`]: a message fit for the console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SitesFormatError(pub String);

impl fmt::Display for SitesFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SitesFormatError {}

impl DeepRun {
    pub fn new() -> DeepRun {
        DeepRun::default()
    }

    /// Windows blocked so far.
    pub fn blocked(&self) -> usize {
        self.blocked.lock().unwrap().len()
    }

    /// The window's two rooms: the parts of its id before the length.
    pub fn ends(id: &str) -> (String, String) {
        let first = id.find('|');
        let last = id.rfind('|');
        match (first, last) {
            (Some(first), Some(last)) if last > first => (id[..first].to_string(), id[first + 1..last].to_string()),
            _ => (id.to_string(), id.to_string()),
        }
    }

    /// Remembers the window with this id as blocked: it hit a per-window limit.
    pub fn block(&self, id: &str) {
        self.blocked.lock().unwrap().insert(Self::ends(id));
    }

    /// The test `SiteClimbOptions::contains_blocked` asks for, for the
    /// trajectory with these state keys (one per prefix, as the optimiser's):
    /// whether `[i, j]` contains a blocked window, i.e. one whose start room
    /// lies at or after `i` and whose end room at or before `j`. The blocked
    /// windows are located once, here: a start at its first occurrence, an end
    /// at its first occurrence after the start. One whose rooms no longer both
    /// appear (a splice went through it) is gone, and blocks nothing.
    pub fn contains_blocked(&self, keys: &[String]) -> BlockedTest {
        let blocked: Vec<(String, String)> = self.blocked.lock().unwrap().iter().cloned().collect();
        if blocked.is_empty() {
            return Box::new(|_, _| false);
        }

        let mut positions: HashMap<&str, Vec<i32>> = HashMap::new();
        for (i, key) in keys.iter().enumerate() {
            positions.entry(key.as_str()).or_default().push(i as i32);
        }

        let mut spans: Vec<(i32, i32)> = Vec::new();
        for (start, end) in &blocked {
            if let (Some(starts), Some(ends)) = (positions.get(start.as_str()), positions.get(end.as_str())) {
                let s = starts[0];
                let e = ends.iter().copied().find(|&x| x > s).unwrap_or(-1);
                if e > s {
                    spans.push((s, e));
                }
            }
        }

        Box::new(move |i, j| spans.iter().any(|&(s, e)| i <= s && e <= j))
    }

    /// Parses `--sites a-b,c-d`: spans of trajectory indices, each
    /// `0 <= a < b <= length`. The error is C#'s `FormatException` message.
    pub fn parse_sites(text: &str, length: i32) -> Result<Vec<(i32, i32)>, SitesFormatError> {
        let mut sites = Vec::new();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let ends: Vec<&str> = part.split('-').collect();
            let parsed = if ends.len() == 2 { parse_digits(ends[0]).zip(parse_digits(ends[1])) } else { None };
            let Some((a, b)) = parsed else {
                return Err(SitesFormatError(format!("--sites: '{part}' is not a span a-b")));
            };

            if a >= b || b > length {
                return Err(SitesFormatError(format!(
                    "--sites: {part} must have start < end <= {length} (the solution's length)"
                )));
            }

            sites.push((a, b));
        }

        if sites.is_empty() {
            return Err(SitesFormatError("--sites: no spans given (expected a-b,c-d)".to_string()));
        }

        Ok(sites)
    }

    /// Carries spans of the **starting** solution over to the current one,
    /// given `diff` = `SolutionDiff::diff` of the current solution against the
    /// starting one. Between the diff's sites the two play the same moves, so
    /// an index there only shifts by the length the sites before it gained or
    /// lost. An index inside a site (a stretch a splice replaced) widens to that
    /// site's ends: a span's start goes to its start, a span's end to its end,
    /// so a site that was itself shortened stays covered by the new moves
    /// instead of being lost.
    pub fn map_sites(diff: &[DiffSite], sites: &[(i32, i32)], length: i32) -> Vec<(i32, i32)> {
        let map = |x: i32, end: bool| -> i32 {
            let mut offset: i64 = 0;
            for d in diff {
                if x as i64 <= d.ref_start as i64 {
                    break;
                }

                if (x as i64) < d.ref_end as i64 {
                    return if end { d.end as i32 } else { d.start as i32 };
                }

                offset += d.length_delta() as i64;
            }

            (x as i64 + offset).clamp(0, length as i64) as i32
        };

        sites.iter().map(|&(s, e)| (map(s, false), map(e, true))).collect()
    }
}

/// C# `int.TryParse(text, NumberStyles.None, InvariantCulture)`: ASCII digits only.
fn parse_digits(text: &str) -> Option<i32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    text.parse().ok()
}
