//! Files of the best solutions known, `ff2/solutions/<No>_<Room>.txt`. The head of a file says
//! what is known of the room, the moves follow after an empty line.

use crate::level::{Level, ff2_root};
use crate::solution::{self, Move, Verdict};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub moves: Vec<Move>,
    pub stars: usize,
    /// No solution with all stars has fewer moves than this.
    pub at_least: u32,
    /// What the exact search that showed the bound took.
    pub effort: Option<Effort>,
    /// The day the solution was proven shortest, or else the day of the present bound, as `today`
    /// gives it. Another search that shows the same does not change it.
    pub recorded: Option<String>,
}

/// The work of one exact search, as `search::Report` gives it. The line in the file ends with "by
/// layers" for a search by layers; all others are A*.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Effort {
    pub expanded: u64,
    pub stored: u64,
    pub seconds: f64,
    pub bytes: u64,
    /// See `search::Report::growth`.
    pub growth: f64,
    pub layers: bool,
}

impl Effort {
    fn text(&self) -> String {
        let method = if self.layers { ", by layers" } else { "" };
        format!(
            "{} expanded, {} stored, {:.1} s, {} bytes, growth {:.4}{method}",
            self.expanded, self.stored, self.seconds, self.bytes, self.growth
        )
    }

    fn parse(text: &str) -> Option<Effort> {
        let mut e = Effort::default();
        for part in text.split(", ") {
            match part.split_once(' ')? {
                ("growth", g) => e.growth = g.parse().ok()?,
                ("by", "layers") => e.layers = true,
                (n, "expanded") => e.expanded = n.parse().ok()?,
                (n, "stored") => e.stored = n.parse().ok()?,
                (n, "s") => e.seconds = n.parse().ok()?,
                (n, "bytes") => e.bytes = n.parse().ok()?,
                _ => return None,
            }
        }
        Some(e)
    }
}

impl Record {
    /// Is this solution with all stars proven to be a shortest one?
    pub fn proven(&self, level: &Level) -> bool {
        self.complete(level) && self.at_least as usize >= self.moves.len()
    }

    pub fn complete(&self, level: &Level) -> bool {
        !self.moves.is_empty() && self.stars == level.stars()
    }

    /// More stars first, then fewer moves.
    fn better_than(&self, other: &Record) -> bool {
        if self.moves.is_empty() || other.moves.is_empty() {
            return !self.moves.is_empty();
        }
        (self.stars, other.moves.len()) > (other.stars, self.moves.len())
    }
}

pub fn file_name(level: &Level) -> String {
    match level.number {
        Some(n) => format!("{n:03}_{}.txt", level.name),
        None => format!("{}.txt", level.name),
    }
}

pub fn folder() -> PathBuf {
    ff2_root().join("solutions")
}

pub fn read(dir: &Path, level: &Level) -> Result<Record, String> {
    let path = dir.join(file_name(level));
    let bad = |e: String| format!("{}: {e}", path.display());
    // Only a file that is not there is an empty one. A file that cannot be read may hold a
    // better solution, and the next one stored would replace it.
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Record::default()),
        Err(e) => return Err(bad(e.to_string())),
    };
    let text = text.replace('\r', "");
    let (head, moves) = text.split_once("\n\n").ok_or(bad("no moves".into()))?;
    let mut record = Record {
        moves: solution::parse(moves).map_err(bad)?,
        ..Record::default()
    };
    for line in head.lines() {
        let Some((key, value)) = line.split_once(": ") else {
            return Err(bad(format!("unexpected line {line}")));
        };
        let number = value.split(' ').next().and_then(|v| v.parse().ok());
        let number = || number.ok_or(bad(format!("no number in {line}")));
        match key {
            "recorded" if is_day(value) => record.recorded = Some(value.to_string()),
            "recorded" => return Err(bad(format!("no day in {line}"))),
            "stars" => record.stars = number()? as usize,
            "at least" => record.at_least = number()?,
            "search" => {
                record.effort =
                    Some(Effort::parse(value).ok_or(bad(format!("unreadable line {line}")))?)
            }
            _ => {}
        }
    }
    Ok(record)
}

fn text(level: &Level, r: &Record) -> String {
    let mut out = format!("room: {}\n", level.name);
    if let (Some(n), Some(t)) = (level.number, &level.title) {
        out = format!("room: {n} {t} ({})\n", level.name);
    }
    out += &format!("moves: {}\n", r.moves.len());
    out += &format!("stars: {} of {}\n", r.stars, level.stars());
    out += &format!("at least: {}", r.at_least);
    out += match r.proven(level) {
        true => " (proven: no shorter solution with all stars)\n",
        false => "\n",
    };
    if let Some(e) = &r.effort {
        out += &format!("search: {}\n", e.text());
    }
    if let Some(day) = &r.recorded {
        out += &format!("recorded: {day}\n");
    }
    out.push('\n');
    let mut line = 0;
    for part in solution::format(&r.moves).split(' ') {
        if line > 0 && line + part.len() > 96 {
            out.push('\n');
            line = 0;
        } else if line > 0 {
            out.push(' ');
            line += 1;
        }
        out += part;
        line += part.len();
    }
    out.push('\n');
    out
}

/// Stores a solution if it is better than the one in the file, and a bound if it is higher,
/// together with what the exact search that showed it took (kept for an equal bound only when
/// none was known). A higher bound and a proof get today's date. The solution is checked by the
/// literal rules first. Returns whether the file changed.
pub fn record(
    dir: &Path,
    level: &Level,
    moves: &[Move],
    at_least: u32,
    effort: Option<Effort>,
) -> Result<bool, String> {
    record_by(solution::verify, dir, level, moves, at_least, effort)
}

/// How a solution is checked: `solution::verify` or `solution::verify_uncounted`.
pub type Check = fn(&Level, &[Move]) -> Result<Verdict, String>;

/// As `record`, with another check of the solution.
pub fn record_by(
    check: Check,
    dir: &Path,
    level: &Level,
    moves: &[Move],
    at_least: u32,
    effort: Option<Effort>,
) -> Result<bool, String> {
    let old = read(dir, level)?;
    let mut new = old.clone();
    if !moves.is_empty() {
        let v = check(level, moves).map_err(|e| format!("{}: {e}", level.name))?;
        let found = Record {
            moves: moves.to_vec(),
            stars: v.stars,
            ..Record::default()
        };
        if found.better_than(&old) {
            (new.moves, new.stars) = (found.moves, found.stars);
        }
    }
    new.at_least = old.at_least.max(at_least);
    if effort.is_some()
        && at_least > 0
        && (at_least > old.at_least || at_least == old.at_least && old.effort.is_none())
    {
        new.effort = effort;
    }
    if new.at_least > old.at_least || new.proven(level) && !old.proven(level) {
        new.recorded = Some(today());
    }
    if new == old {
        return Ok(false);
    }
    if new.complete(level) && new.at_least as usize > new.moves.len() {
        return Err(format!(
            "{}: {} moves, but a search says at least {}",
            level.name,
            new.moves.len(),
            new.at_least
        ));
    }
    write(dir, level, &new)?;
    Ok(true)
}

/// Stores the moves of the solution in the file in another order. Returns whether the file changed.
pub fn reorder(dir: &Path, level: &Level, moves: &[Move]) -> Result<bool, String> {
    let mut r = read(dir, level)?;
    if r.moves == moves {
        return Ok(false);
    }
    let v = solution::verify(level, moves).map_err(|e| format!("{}: {e}", level.name))?;
    if (v.moves, v.stars) != (r.moves.len(), r.stars) {
        return Err(format!("{}: not the same solution", level.name));
    }
    r.moves = moves.to_vec();
    write(dir, level, &r)?;
    Ok(true)
}

/// Sets the bound in the file back to 0, when the searches that found it can no longer be
/// trusted (a fixed mistake in the rules). The solution stays. Returns whether the file changed.
pub fn forget_bound(dir: &Path, level: &Level) -> Result<bool, String> {
    let mut r = read(dir, level)?;
    if r.at_least == 0 && r.effort.is_none() {
        return Ok(false);
    }
    r.at_least = 0;
    r.effort = None;
    r.recorded = None;
    write(dir, level, &r)?;
    Ok(true)
}

fn write(dir: &Path, level: &Level, r: &Record) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(file_name(level));
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, text(level, r))
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The local date, as 2026-12-24.
#[cfg(windows)]
pub fn today() -> String {
    // SAFETY: SYSTEMTIME is plain data, so zeroed is valid, and the function only fills it in.
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

/// The date in UTC, as 2026-12-24: the standard library knows no time zones.
#[cfg(not(windows))]
pub fn today() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let mut days = now.map_or(0, |d| d.as_secs() / 86_400);
    let leap = |y: u64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let mut year = 1970;
    while days >= 365 + leap(year) as u64 {
        days -= 365 + leap(year) as u64;
        year += 1;
    }
    let mut month = 1;
    for long in [
        31,
        28 + leap(year) as u64,
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
    ] {
        if days < long {
            break;
        }
        days -= long;
        month += 1;
    }
    format!("{year:04}-{month:02}-{:02}", days + 1)
}

fn is_day(text: &str) -> bool {
    text.len() == 10
        && (text.bytes().enumerate()).all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// Best all-star solutions of the hall of fame by room number, from
/// `docs/ff2-best-results.csv`.
pub fn hall_of_fame() -> Vec<(u32, u32)> {
    let path = ff2_root().join("docs/ff2-best-results.csv");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let head: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
    let column = |name| head.iter().position(|h| *h == name);
    let (Some(number), Some(moves)) = (column("level"), column("best_moves")) else {
        return Vec::new();
    };
    lines
        .filter_map(|l| {
            let cells = cells(l);
            Some((
                cells.get(number)?.parse().ok()?,
                cells.get(moves)?.parse().ok()?,
            ))
        })
        .collect()
}

/// The cells of one line of a CSV file.
fn cells(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Effort, is_day, today};

    #[test]
    fn today_is_a_day() {
        assert!(
            is_day(&today()) && today().as_str() > "2026-12-23",
            "{}",
            today()
        );
        assert!(!is_day("24. 12. 26") && !is_day("2026-12-2") && !is_day("2026/12/24"));
    }

    #[test]
    fn effort_reads_back() {
        for layers in [false, true] {
            let e = Effort {
                expanded: 127_659_485,
                stored: 85_795_420,
                seconds: 27.7,
                bytes: 2_697_000_000,
                growth: 1.2512,
                layers,
            };
            assert_eq!(Effort::parse(&e.text()), Some(e));
        }
        assert_eq!(Effort::parse("12 expanded, 3 kilos"), None);
    }
}
