//! Golden files: outputs the Rust suite owns and pins, checked in under
//! `solver/rust/tests-data/golden/` (see the README's "Golden files and
//! baselines"). A golden test always runs and compares Rust's output to the
//! file exactly; with `UPDATE_BASELINE=1` it rewrites the file from Rust's
//! output instead and passes, so a deliberate change is one regeneration plus
//! a reviewed diff.
//!
//! Most golden files are a sequence of keyed blocks (one per level or case),
//! each trial checking one block: [`BlockFile`]. Files are written with LF line
//! ends and read with CRLF folded to LF (git's `core.autocrlf` may check them
//! out either way).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// `solver/rust/tests-data/golden`.
pub fn golden_dir() -> PathBuf {
    crate::rust_tests_data_dir().join("golden")
}

/// A file in [`golden_dir`].
pub fn golden_path(name: &str) -> PathBuf {
    golden_dir().join(name)
}

/// `UPDATE_BASELINE=1`: rewrite golden files and baselines instead of comparing.
pub fn update_baseline() -> bool {
    std::env::var("UPDATE_BASELINE").as_deref() == Ok("1")
}

/// Reads a text file with CRLF folded to LF; `None` if it does not exist.
pub fn read_text(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text.replace("\r\n", "\n")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("{}: {e}", path.display()),
    }
}

/// Writes `text` (LF line ends), creating the directory.
pub fn write_text(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// `None` when the texts are equal, else a report of the first differing line
/// with a few lines of context (long lines are cut around the first differing
/// character).
pub fn first_difference(what: &str, expected: &str, actual: &str) -> Option<String> {
    if expected == actual {
        return None;
    }

    let e: Vec<&str> = expected.lines().collect();
    let a: Vec<&str> = actual.lines().collect();
    let Some(at) = (0..e.len().max(a.len())).find(|&i| e.get(i) != a.get(i)) else {
        return Some(format!("{what}: the lines match but the texts differ (line ends or a final newline)"));
    };

    let mut out =
        format!("{what}: first difference at line {} (golden has {} lines, Rust {})\n", at + 1, e.len(), a.len());
    for i in at.saturating_sub(3)..at {
        out.push_str(&format!("    {:>5}   {}\n", i + 1, clip(e[i], 0)));
    }

    let (el, al) = (e.get(at).copied(), a.get(at).copied());
    let column = match (el, al) {
        (Some(x), Some(y)) => x.bytes().zip(y.bytes()).take_while(|(p, q)| p == q).count(),
        _ => 0,
    };
    out.push_str(&format!("  - {:>5}   {}\n", at + 1, el.map_or("<end of golden file>".into(), |l| clip(l, column))));
    out.push_str(&format!("  + {:>5}   {}\n", at + 1, al.map_or("<end of Rust output>".into(), |l| clip(l, column))));
    out.push_str(
        "  (- golden, + Rust; if the change is intended, regenerate with UPDATE_BASELINE=1 and review the diff)",
    );
    Some(out)
}

/// A line for display: at most ~200 characters, cut around byte `column`.
fn clip(line: &str, column: usize) -> String {
    const MAX: usize = 200;
    if line.len() <= MAX {
        return line.to_string();
    }

    let mut start = column.saturating_sub(MAX / 2).min(line.len() - MAX);
    while !line.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + MAX).min(line.len());
    while !line.is_char_boundary(end) {
        end += 1;
    }
    format!("{}{}{}", if start > 0 { "..." } else { "" }, &line[start..end], if end < line.len() { "..." } else { "" })
}

/// Compares `actual` to the whole golden file `name`, or rewrites the file with
/// `UPDATE_BASELINE=1`. For files checked by a single trial.
pub fn check_file(name: &str, actual: &str) {
    let path = golden_path(name);
    if update_baseline() {
        let before = read_text(&path);
        write_text(&path, actual);
        println!("UPDATE_BASELINE=1: {} {}", status(before.as_deref(), actual), path.display());
        return;
    }

    let expected =
        read_text(&path).unwrap_or_else(|| panic!("{} is missing - create it with UPDATE_BASELINE=1", path.display()));
    if let Some(report) = first_difference(name, &expected, actual) {
        panic!("{report}");
    }
}

fn status(before: Option<&str>, after: &str) -> &'static str {
    match before {
        None => "new",
        Some(b) if b == after => "unchanged",
        Some(_) => "CHANGED",
    }
}

/// A golden file made of keyed blocks in a fixed order, optionally after a
/// preamble (a CSV header, comment lines). Each trial checks one block with
/// [`BlockFile::check`]; with `UPDATE_BASELINE=1` the trial replaces its block
/// and rewrites the whole file (blocks in `order`, keys no longer in `order`
/// dropped), so a filtered run updates only the blocks it ran.
pub struct BlockFile {
    path: PathBuf,
    order: Vec<String>,
    preamble: String,
    /// The blocks: as read, then as rewritten in update mode.
    blocks: Mutex<BTreeMap<String, String>>,
}

impl BlockFile {
    /// Reads `name` from [`golden_dir`] (a missing file reads as empty).
    /// `key_of(line)` names the block a line starts: a line where it returns a
    /// key different from the current block's starts a new block; `None` (or
    /// the same key) continues the current one. Lines before the first block
    /// are the preamble.
    pub fn load(name: &str, order: Vec<String>, key_of: impl Fn(&str) -> Option<String>) -> BlockFile {
        let path = golden_path(name);
        let text = read_text(&path).unwrap_or_default();
        let mut preamble = String::new();
        let mut blocks = BTreeMap::new();
        let mut current: Option<(String, String)> = None;
        for line in text.split_inclusive('\n') {
            let key = key_of(line.trim_end_matches('\n'));
            match (&mut current, key) {
                (Some((k, block)), Some(key)) if *k == key => block.push_str(line),
                (_, Some(key)) => {
                    if let Some((k, block)) = current.take() {
                        blocks.insert(k, block);
                    }
                    current = Some((key, line.to_string()));
                }
                (Some((_, block)), None) => block.push_str(line),
                (None, None) => preamble.push_str(line),
            }
        }

        if let Some((k, block)) = current {
            blocks.insert(k, block);
        }

        BlockFile { path, order, preamble, blocks: Mutex::new(blocks) }
    }

    /// Replaces the preamble written in update mode (one generated by the test).
    pub fn with_preamble(mut self, preamble: impl Into<String>) -> BlockFile {
        self.preamble = preamble.into();
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The preamble as read (or as set by [`BlockFile::with_preamble`]).
    pub fn preamble(&self) -> &str {
        &self.preamble
    }

    /// The golden block for `key`, if any.
    pub fn get(&self, key: &str) -> Option<String> {
        self.lock().get(key).cloned()
    }

    /// Compares `actual` to the block `key` (panics with the first differing
    /// line), or in update mode stores it and rewrites the file.
    pub fn check(&self, key: &str, actual: &str) {
        if update_baseline() {
            let mut blocks = self.lock();
            let state = status(blocks.get(key).map(String::as_str), actual);
            blocks.insert(key.to_string(), actual.to_string());
            let mut text = self.preamble.clone();
            for k in &self.order {
                if let Some(block) = blocks.get(k) {
                    text.push_str(block);
                }
            }
            write_text(&self.path, &text);
            println!("UPDATE_BASELINE=1: {} {state}: {key}", self.path.display());
            return;
        }

        let Some(expected) = self.get(key) else {
            panic!("{key}: not in {} - add it with UPDATE_BASELINE=1", self.path.display());
        };
        if let Some(report) = first_difference(key, &expected, actual) {
            panic!("{report}");
        }
    }

    /// The blocks; a trial that panicked while holding the lock left them intact.
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        self.blocks.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The file holds exactly the blocks in `order`, in that order (no stale
    /// or missing blocks). Passes in update mode, where the rewrite fixes it.
    pub fn check_keys(&self) {
        if update_baseline() {
            return;
        }

        let text = read_text(&self.path)
            .unwrap_or_else(|| panic!("{} is missing - create it with UPDATE_BASELINE=1", self.path.display()));
        let blocks = self.lock();
        let missing: Vec<&String> = self.order.iter().filter(|k| !blocks.contains_key(*k)).collect();
        let stale: Vec<&String> = blocks.keys().filter(|k| !self.order.contains(k)).collect();
        assert!(
            missing.is_empty() && stale.is_empty(),
            "{}: missing blocks {missing:?}, stale blocks {stale:?} - regenerate with UPDATE_BASELINE=1",
            self.path.display()
        );
        let mut ordered = self.preamble.clone();
        for k in &self.order {
            ordered.push_str(&blocks[k]);
        }
        assert!(ordered == text, "{}: blocks out of order - regenerate with UPDATE_BASELINE=1", self.path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difference_report() {
        assert_eq!(first_difference("x", "a\nb\n", "a\nb\n"), None);
        let report = first_difference("x", "a\nb\nc\n", "a\nB\nc\n").unwrap();
        assert!(report.starts_with("x: first difference at line 2 (golden has 3 lines, Rust 3)"), "{report}");
        assert!(report.contains("  -     2   b\n  +     2   B\n"), "{report}");
        let report = first_difference("x", "a\n", "a\nb\n").unwrap();
        assert!(report.contains("<end of golden file>"), "{report}");
        let long_a = format!("{}a{}", "x".repeat(500), "y".repeat(500));
        let long_b = format!("{}b{}", "x".repeat(500), "y".repeat(500));
        let report = first_difference("x", &long_a, &long_b).unwrap();
        assert!(report.lines().all(|l| l.len() < 260), "{report}");
    }
}
