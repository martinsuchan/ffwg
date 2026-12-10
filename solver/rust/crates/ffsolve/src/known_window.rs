//! Port of `KnownWindow.cs`: one line of an `improve --state` file, a window
//! searched and the limits it was searched under. A window is known by its id
//! (the two rooms and its length), so it stays known when a splice elsewhere
//! moves it along the solution, and a resumed run skips it. Same format as C#,
//! so either tool resumes the other's state file.

use ff_search::window_optimizer::WindowOutcome;

use crate::cli::{parse_int, parse_long};

/// C# record `KnownWindow`. No limit: `node_limit`/`window_bytes` = `i64::MAX`,
/// `window_seconds` = 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownWindow {
    pub id: String,
    pub outcome: String,
    pub bound: i32,
    pub length: i32,
    pub nodes: i64,
    pub node_limit: i64,
    pub window_seconds: i32,
    pub window_bytes: i64,
    pub heuristic: String,
}

impl KnownWindow {
    pub const HEADER: &'static str = "id;outcome;bound;length;nodes;nodeLimit;windowSeconds;windowBytes;heuristic";

    /// Whether nothing is left to find in this window under the current
    /// limits: it was ruled out, or it stopped at a limit no smaller than the
    /// current one. A bigger limit searches it again, and so does a different
    /// bound: one that prunes more may get further on the same budget.
    pub fn covers(&self, node_limit: i64, window_seconds: i32, window_bytes: i64, heuristic: &str) -> bool {
        match self.outcome.as_str() {
            "none" => true,
            _ if self.heuristic != heuristic => false,
            "node-limit" => self.node_limit >= node_limit,
            "memory-limit" => self.window_bytes >= window_bytes,
            "window-time" => window_seconds > 0 && self.window_seconds >= window_seconds,
            _ => false,
        }
    }

    /// The outcome as the state file and the window log spell it.
    pub fn name(outcome: WindowOutcome) -> &'static str {
        match outcome {
            WindowOutcome::Shortcut => "shortcut",
            WindowOutcome::NoShortcut => "none",
            WindowOutcome::NodeLimit => "node-limit",
            WindowOutcome::MemoryLimit => "memory-limit",
            WindowOutcome::WindowTimeLimit => "window-time",
            WindowOutcome::Stopped => "stopped",
        }
    }

    /// The state file line; no limit is written as -1.
    pub fn to_line(&self) -> String {
        format!(
            "{};{};{};{};{};{};{};{};{}",
            self.id,
            self.outcome,
            self.bound,
            self.length,
            self.nodes,
            if self.node_limit == i64::MAX { -1 } else { self.node_limit },
            if self.window_seconds <= 0 { -1 } else { self.window_seconds },
            if self.window_bytes == i64::MAX { -1 } else { self.window_bytes },
            self.heuristic
        )
    }

    /// A state file line, or `None` if it is not one (the header included).
    pub fn parse(line: &str) -> Option<KnownWindow> {
        let f: Vec<&str> = line.split(';').collect();
        // The first state files had no heuristic column: they were all Manhattan.
        if !matches!(f.len(), 8 | 9) {
            return None;
        }

        let bound = parse_int(f[2])?;
        let length = parse_int(f[3])?;
        let nodes = parse_long(f[4])?;
        let node_limit = parse_long(f[5])?;
        let seconds = parse_int(f[6])?;
        let bytes = parse_long(f[7])?;
        Some(KnownWindow {
            id: f[0].to_string(),
            outcome: f[1].to_string(),
            bound,
            length,
            nodes,
            node_limit: if node_limit < 0 { i64::MAX } else { node_limit },
            window_seconds: if seconds < 0 { 0 } else { seconds },
            window_bytes: if bytes < 0 { i64::MAX } else { bytes },
            heuristic: if f.len() == 9 { f[8].to_string() } else { "manhattan".to_string() },
        })
    }
}
