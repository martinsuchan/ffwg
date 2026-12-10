//! Port of `GrowPolicy.cs`: `improve --grow-per-start` (solver/docs/030). With
//! `--grow`, a window that hits a per-window limit stops only its own start,
//! not the whole run:
//!
//! - The next sizes skip every window that starts in that room. A window of
//!   the same start and a greater length would need still more, so it would
//!   hit the limit too.
//! - The other starts go on growing.
//!
//! A start is known by its room, the first part of the window id
//! (`startKey|endKey|length`), so it stays blocked when a splice before it
//! moves it along the solution. Thread-safe: the workers report concurrently.

use std::collections::HashSet;
use std::sync::Mutex;

/// C# `GrowPolicy`.
#[derive(Debug, Default)]
pub struct GrowPolicy {
    inner: Mutex<Sets>,
}

#[derive(Debug, Default)]
struct Sets {
    blocked: HashSet<String>,
    blocked_at_size: HashSet<String>,
}

impl GrowPolicy {
    pub fn new() -> GrowPolicy {
        GrowPolicy::default()
    }

    /// The room a window starts in: the first part of its id.
    pub fn start_of(id: &str) -> &str {
        id.find('|').map_or(id, |bar| &id[..bar])
    }

    /// Starts blocked so far.
    pub fn blocked(&self) -> usize {
        self.inner.lock().unwrap().blocked.len()
    }

    /// Windows of the current size skipped because their start is blocked.
    pub fn blocked_at_size(&self) -> usize {
        self.inner.lock().unwrap().blocked_at_size.len()
    }

    /// A window from this start hit a per-window limit: the start grows no further.
    pub fn limited(&self, id: &str) {
        self.inner.lock().unwrap().blocked.insert(Self::start_of(id).to_string());
    }

    /// Whether to skip this window because its start is blocked. A skipped
    /// window is counted for [`GrowPolicy::blocked_at_size`].
    pub fn skips(&self, id: &str) -> bool {
        let mut sets = self.inner.lock().unwrap();
        if !sets.blocked.contains(Self::start_of(id)) {
            return false;
        }

        sets.blocked_at_size.insert(id.to_string());
        true
    }

    /// A new size begins: its skipped windows are counted afresh.
    pub fn next_size(&self) {
        self.inner.lock().unwrap().blocked_at_size.clear();
    }

    /// The windows a round of `size` lists over a solution of `length` moves,
    /// on `stride`: the full-length ones, plus the last one off the stride (as
    /// `WindowOptimizer` lists them).
    pub fn window_count(length: i32, size: i32, stride: i32) -> i32 {
        if length < 2 {
            return 0;
        }

        let last = (length - size).max(0);
        last / stride + 1 + i32::from(last % stride != 0)
    }
}
