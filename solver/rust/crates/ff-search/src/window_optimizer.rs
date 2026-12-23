//! Port of `WindowOptimizer.cs` (+ `WindowOptimizer.Sites.cs` in [`sites`]):
//! shortens an existing solution by re-solving windows of it. For each window
//! `[i, j]` along the move string, it searches for a shorter path from the state
//! at step `i` to the state at step `j`; anything shorter is spliced in, and the
//! rest of the solution still replays because the two states are identical by
//! the state key.
//!
//! Why windows rather than solving outright: the bundled solutions are already
//! near-optimal, so the remaining slack is local, and a window is a far easier
//! search than a level. A window has a fixed start AND a fixed goal state, which
//! admits a much sharper heuristic than "get both fish out", and it is bounded: a
//! path is only interesting if it is shorter than the segment it replaces, so the
//! cost limit is `j - i - 1`. Splicing preserves both endpoints, so it finds
//! local shortcuts and never a globally different route (solver/docs/003).
//!
//! **Rounds.** Each round searches every window of the current solution - in
//! parallel, each worker with its own room and state table - and then splices in
//! the shortcuts found, left to right, skipping any that overlaps one already
//! taken. The rounds repeat until one finds nothing. A window that found nothing
//! is remembered by its two rooms and its length and not searched again. The
//! result is the same on any number of threads.
//!
//! **The search inside a window** ([`search`]) is the main solver's machinery
//! (solver/docs/027): the level reduction's mobile models, the bit-packed key in
//! a [`StateStore`](crate::state_store::StateStore), a
//! [`BucketQueue`](crate::bucket_queue::BucketQueue), and the undo restore
//! between the moves of one expansion, with docs/028's reversal skipping plus
//! the window's own rule (a turn after a fast horizontal step is kept only as
//! the window's last move).
//!
//! Port notes: callbacks are `Arc<dyn Fn + Send + Sync>` (C# delegates; called
//! from the workers, concurrently, exactly where C# calls them). Workers are
//! scoped std threads taking windows from an atomic counter, as C#'s
//! `Interlocked.Increment`. Move strings must be ASCII (every move symbol and
//! the block token are), so byte indices are move indices. C# exceptions become
//! [`WindowError`] (argument / invalid-operation, same messages).

pub mod own_length;
mod search;
mod shared;
pub mod sites;

use std::collections::{BinaryHeap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ff_physics::{Level, Room, RoomSnapshot, UnitDef};

use crate::level_reduction::LevelReduction;
use crate::thread_clock::ThreadClock;

pub use own_length::KnownLength;
pub use sites::{BlockedTest, ContainsBlockedFn, SiteClimbOptions, SitesFn, StartedFn};

use search::WindowSearch;
use shared::{Replayer, Shared, Trajectory};

// ------------------------------------------------------------------- types --

/// C# `OptimizeResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptimizeResult {
    pub moves: String,
    pub original_length: i32,
    pub passes: i32,
    pub nodes_explored: i64,
    pub windows_improved: i32,
    /// Windows actually searched; the ones known from an earlier round to hold no shortcut are skipped.
    pub windows_searched: i32,
    /// Stopped by [`WindowOptions::time_limit`] before reaching a fixpoint.
    pub timed_out: bool,
}

impl OptimizeResult {
    pub fn saved(&self) -> i32 {
        self.original_length - self.moves.len() as i32
    }
}

/// One rung of a ladder ([`WindowOptimizer::ladder`]): the window of `window`
/// moves from the ladder's start. `expanded` counts the expansions (the
/// physics). `skipped` counts the nodes popped but not expanded again, because
/// they were already complete. `rescored` counts the stored states re-scored
/// for this rung's target. A fresh search has neither of the last two.
#[derive(Clone, Debug, PartialEq)]
pub struct LadderRung {
    pub window: i32,
    pub outcome: WindowOutcome,
    pub bound: i32,
    pub shortcut: Option<String>,
    pub expanded: i64,
    pub skipped: i64,
    pub rescored: i64,
    pub stored: i32,
    pub seconds: f64,
}

/// One start of the ladder experiment: the fresh windows and the incremental ladder.
#[derive(Clone, Debug, PartialEq)]
pub struct LadderStart {
    pub start: i32,
    pub fresh: Vec<LadderRung>,
    pub incremental: Vec<LadderRung>,
}

/// How one window's search ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowOutcome {
    /// A shorter path was found.
    Shortcut,
    /// Proven: no path shorter than the window exists between its two rooms.
    NoShortcut,
    /// Gave up at [`WindowOptions::node_limit`]; anything shorter than the reported bound is ruled out.
    NodeLimit,
    /// Gave up at [`WindowOptions::window_memory_limit`]; as for the node limit.
    MemoryLimit,
    /// Gave up at [`WindowOptions::window_time_limit`]; as for the node limit.
    WindowTimeLimit,
    /// The whole run stopped ([`WindowOptions::time_limit`]); not counted as searched.
    Stopped,
}

impl WindowOutcome {
    /// The C# member name (`Shortcut`, `NoShortcut`, ...), as `ToString()` prints it.
    pub fn name(self) -> &'static str {
        match self {
            WindowOutcome::Shortcut => "Shortcut",
            WindowOutcome::NoShortcut => "NoShortcut",
            WindowOutcome::NodeLimit => "NodeLimit",
            WindowOutcome::MemoryLimit => "MemoryLimit",
            WindowOutcome::WindowTimeLimit => "WindowTimeLimit",
            WindowOutcome::Stopped => "Stopped",
        }
    }
}

impl fmt::Display for WindowOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The lower bound a window's search prunes with: the moves still needed to
/// turn the current room into the window's target room. All are admissible, so
/// they change how much is searched, never what is found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowHeuristic {
    /// None: plain breadth-first search. For tests.
    None,
    /// Each fish's straight-line (Manhattan) distance to its target cell, plus a turn; the sum over the fish.
    Manhattan,
    /// As `Manhattan`, but measured around the walls (`RelaxedDistance`), facing included.
    Walls,
    /// `Walls`, or the item that is furthest from its target if that is more
    /// (|dx| + rise, each a pushed move; items combined by their maximum).
    #[default]
    WallsAndItems,
}

/// The order a round's windows are searched in. It changes what a stopped run
/// has covered, not the result of a finished one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowOrder {
    /// From the start of the solution to its end.
    #[default]
    Sequential,
    /// Spread out: the first windows, one per thread, start at 1/(n+1),
    /// 2/(n+1)... of the solution; every later one starts in the middle of the
    /// widest stretch of starts not yet taken.
    Spread,
}

/// One window's search, as reported to [`WindowOptions::window_done`]. `bound`
/// is how far the search got: no path between the two rooms is shorter than
/// it. It equals `length()` when a shortcut is ruled out, and is the
/// shortcut's length when one is found.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowReport {
    pub pass: i32,
    pub start: i32,
    pub end: i32,
    pub outcome: WindowOutcome,
    pub bound: i32,
    pub nodes: i64,
    pub stored: i32,
    pub seconds: f64,
    pub id: String,
}

impl WindowReport {
    pub fn length(&self) -> i32 {
        self.end - self.start
    }

    /// Stopped by one of the per-window limits: searched as far as they allowed, not proven.
    pub fn hit_limit(&self) -> bool {
        matches!(self.outcome, WindowOutcome::NodeLimit | WindowOutcome::MemoryLimit | WindowOutcome::WindowTimeLimit)
    }
}

/// [`WindowOptions::block`]: `moves` played as one move, written `token` in the
/// window search. It may start only where the fish model `pusher` pushes,
/// blocked, against the model `touched` (windoze: the big fish against the bonus
/// window, the touch its script waits for), and only where all of its moves can
/// be played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtomicBlock {
    pub moves: String,
    pub token: char,
    pub pusher: usize,
    pub touched: usize,
}

impl AtomicBlock {
    pub fn new(moves: impl Into<String>, token: char, pusher: usize, touched: usize) -> AtomicBlock {
        AtomicBlock { moves: moves.into(), token, pusher, touched }
    }

    /// The solution with the block written as the token; it must occur exactly once.
    pub fn compress(&self, moves: &str) -> Result<String, WindowError> {
        let once = || WindowError::InvalidOperation("the atomic block must occur exactly once in the solution".into());
        let at = moves.find(self.moves.as_str()).ok_or_else(once)?;
        let next = at + moves[at..].chars().next().map_or(1, char::len_utf8);
        if next <= moves.len() && moves[next..].contains(self.moves.as_str()) {
            return Err(once());
        }

        Ok(format!("{}{}{}", &moves[..at], self.token, &moves[at + self.moves.len()..]))
    }

    /// The token written out again.
    pub fn expand(&self, moves: &str) -> String {
        moves.replace(self.token, &self.moves)
    }

    /// Plays the block if it can start here: some push of `pusher` is blocked
    /// and leaves it and `touched` touched (code.lua's `getTouchDir() ~= dir_no`
    /// on both), then every move of the block is legal. `restore` puts the room
    /// back as it was (a push that is not blocked moves something). On false
    /// the room may be anywhere.
    #[doc(hidden)]
    pub fn try_play(&self, room: &mut Room, pusher: &UnitDef, restore: &mut dyn FnMut(&mut Room)) -> bool {
        let mut touched = false;
        for symbol in pusher.symbols() {
            room.clear_touches();
            if room.apply_move(symbol) {
                restore(room); // it moved (or turned): not a blocked push
                continue;
            }

            // A blocked move changes nothing but the touch marks it leaves.
            if room.state(self.pusher).touch_dir != ff_physics::Dir::No
                && room.state(self.touched).touch_dir != ff_physics::Dir::No
            {
                touched = true;
                break;
            }
        }

        if !touched {
            return false;
        }

        for symbol in self.moves.chars() {
            if !room.apply_move(symbol) {
                return false;
            }
        }

        true
    }
}

/// C# `Action<string>`: progress lines, `Improved` solutions.
pub type TextFn = Arc<dyn Fn(&str) + Send + Sync>;
/// C# `Action<WindowReport>`.
pub type WindowDoneFn = Arc<dyn Fn(&WindowReport) + Send + Sync>;
/// C# `Func<string, bool>` (`IsKnownBarren`).
pub type KnownBarrenFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;
/// C# `Func<string, IReadOnlyList<string>, IReadOnlyList<(int Start, int End)>>` (`Windows`).
pub type WindowsFn = Arc<dyn Fn(&str, &[String]) -> Vec<(i32, i32)> + Send + Sync>;
/// C# `Action<LadderStart>` (the ladder's `done`).
pub type LadderDoneFn = Arc<dyn Fn(&LadderStart) + Send + Sync>;

/// How [`WindowOptimizer::optimize`] searches (C# `WindowOptions`; `Default` =
/// the C# defaults, struct update syntax for C#'s `with`).
#[derive(Clone)]
pub struct WindowOptions {
    /// Window length in moves. Bigger reaches further, and costs exponentially more.
    pub window: i32,
    /// Gap between window starts. 1 is exhaustive.
    pub stride: i32,
    /// Per-window search budget in expansions; exceeding it abandons that window, not the run.
    pub node_limit: i64,
    /// Windows searched side by side. The result does not depend on it.
    pub threads: i32,
    /// The order each round's windows are searched in.
    pub order: WindowOrder,
    /// The lower bound each window's search prunes with.
    pub heuristic: WindowHeuristic,
    /// Per-window time budget, in processor time the window's thread used
    /// ([`ThreadClock`]); a window past it is abandoned, as at the node limit.
    pub window_time_limit: Option<Duration>,
    /// Per-window memory budget in bytes: the states this window stored (see
    /// `search.rs`). A window past it is abandoned, as at the node limit.
    pub window_memory_limit: Option<i64>,
    /// Windows known to hold nothing within the current limits, from an
    /// earlier run (by [`WindowReport::id`]): skipped. Lets a stopped run resume.
    pub is_known_barren: Option<KnownBarrenFn>,
    /// Stop after this long, keeping whatever was found. Checked between windows and inside each.
    pub time_limit: Option<Duration>,
    /// Stop after so long without a gain. Only [`WindowOptimizer::optimize_own_length`] knows it.
    pub idle_limit: Option<Duration>,
    /// Whether a window may end with identical items swapped (docs/022).
    pub merge_identical_items: bool,
    /// Skip moves that undo a fast move, as the main solver does (docs/028, the window rules).
    pub skip_reversals: bool,
    /// The only move symbols a window may use; `None` = all of the level's.
    /// Windows whose own moves use any other symbol are skipped (solver/docs/034).
    pub symbols: Option<String>,
    /// A stretch of the solution kept whole, searched as one move (solver/docs/034, 035).
    pub block: Option<AtomicBlock>,
    /// The windows to search instead of the uniform tiling: called at the start
    /// of every pass with the current moves and trajectory keys (moves + 1 of
    /// them); invalid windows (outside, shorter than 2) and repeats are skipped.
    pub windows: Option<WindowsFn>,
    /// Called with a line for each round and each shortcut spliced in.
    pub progress: Option<TextFn>,
    /// Called with the whole solution each time it gets shorter (also mid-round).
    pub improved: Option<TextFn>,
    /// Called after each window's search, from the worker that ran it;
    /// concurrent and in no fixed order with more than one thread.
    pub window_done: Option<WindowDoneFn>,
}

impl Default for WindowOptions {
    fn default() -> WindowOptions {
        WindowOptions {
            window: 16,
            stride: 1,
            node_limit: 2_000_000,
            threads: 1,
            order: WindowOrder::Sequential,
            heuristic: WindowHeuristic::WallsAndItems,
            window_time_limit: None,
            window_memory_limit: None,
            is_known_barren: None,
            time_limit: None,
            idle_limit: None,
            merge_identical_items: true,
            skip_reversals: true,
            symbols: None,
            block: None,
            windows: None,
            progress: None,
            improved: None,
            window_done: None,
        }
    }
}

/// C# exceptions out of the optimiser: `ArgumentException` /
/// `ArgumentOutOfRangeException` (`Argument`) and `InvalidOperationException`
/// (`InvalidOperation`), with the C# messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowError {
    Argument(String),
    InvalidOperation(String),
}

impl WindowError {
    pub fn message(&self) -> &str {
        match self {
            WindowError::Argument(m) | WindowError::InvalidOperation(m) => m,
        }
    }
}

impl fmt::Display for WindowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for WindowError {}

impl From<ff_physics::Error> for WindowError {
    fn from(e: ff_physics::Error) -> WindowError {
        WindowError::InvalidOperation(e.to_string())
    }
}

fn at_least(name: &str, value: i32, min: i32) -> Result<(), WindowError> {
    if value < min {
        return Err(WindowError::Argument(format!(
            "{name} ('{value}') must be greater than or equal to '{min}'. (Parameter '{name}')"
        )));
    }

    Ok(())
}

/// C# `ToString("N0", InvariantCulture)`.
fn n0(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if value < 0 {
        out.push('-');
    }

    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }

        out.push(c);
    }

    out
}

// --------------------------------------------------------------- optimiser --

/// See the module docs.
pub struct WindowOptimizer {
    level: Arc<Level>,
    reduction: Option<LevelReduction>,
}

impl WindowOptimizer {
    pub fn new(level: Arc<Level>, reduction: Option<LevelReduction>) -> WindowOptimizer {
        WindowOptimizer { level, reduction }
    }

    fn reduction_or_verified(&self, moves: &str) -> Result<LevelReduction, WindowError> {
        Ok(match &self.reduction {
            Some(r) => r.clone(),
            None => LevelReduction::verified(&self.level, Some(moves))?,
        })
    }

    fn reduction_or_computed(&self) -> Result<LevelReduction, WindowError> {
        Ok(match &self.reduction {
            Some(r) => r.clone(),
            None => LevelReduction::compute(&self.level)?,
        })
    }

    fn not_valid(&self) -> WindowError {
        WindowError::InvalidOperation(format!(
            "{}: the input is not a valid move string for this level",
            self.level.name
        ))
    }

    /// C#'s positional overload `Optimize(moves, window, stride, nodeLimit, progress)`.
    pub fn optimize_with(
        &self,
        moves: &str,
        window: i32,
        stride: i32,
        node_limit: i64,
        progress: Option<TextFn>,
    ) -> Result<OptimizeResult, WindowError> {
        self.optimize(moves, &WindowOptions { window, stride, node_limit, progress, ..WindowOptions::default() })
    }

    /// Repeatedly sweeps windows over `moves` until a whole pass finds no improvement.
    pub fn optimize(&self, moves: &str, options: &WindowOptions) -> Result<OptimizeResult, WindowError> {
        at_least("options.Window", options.window, 2)?;
        at_least("options.Stride", options.stride, 1)?;
        at_least("options.Threads", options.threads, 1)?;

        let stopwatch = Instant::now();
        let reduction = self.reduction_or_verified(moves)?;
        let shared = Arc::new(Shared::new(&self.level, reduction, options)?);
        let mut replay = Replayer::new(&shared)?;
        let contexts: Mutex<Vec<WindowSearch>> = Mutex::new(Vec::new());

        let original = moves.len() as i32;

        // With an atomic block the whole run works on the solution with the block
        // written as its token (one move); every solution handed out is written out.
        let block = options.block.as_ref();
        let mut moves: String = match block {
            Some(b) => b.compress(moves)?,
            None => moves.to_string(),
        };

        let full = |m: &str| -> String { block.map_or_else(|| m.to_string(), |b| b.expand(m)) };
        let full_length = |m: &str| -> usize {
            match block {
                Some(b) if m.contains(b.token) => m.len() + b.moves.len() - 1,
                _ => m.len(),
            }
        };
        let mut total_nodes: i64 = 0;
        let mut improved_windows = 0;
        let mut searched_windows = 0;
        let mut timed_out = false;
        let mut barren: HashSet<String> = HashSet::new();
        let partial = Mutex::new(Partial { reported_length: moves.len(), reported: None, replay: None });
        let out_of_time = options.time_limit.map(|limit| move || stopwatch.elapsed() > limit);
        let out_of_time: Option<&(dyn Fn() -> bool + Sync)> = out_of_time.as_ref().map(|f| f as _);

        let mut path: Trajectory = replay.run(&shared, &moves).ok_or_else(|| self.not_valid())?;

        let mut passes = 1;
        loop {
            let pass = passes;
            // This round's windows, minus the ones already known to hold nothing.
            // Only full-length ones: the last ends at the end of the solution.
            // With a stride, the last full window is added even off the stride.
            let mut windows: Vec<(usize, usize, String)> = Vec::new();
            let mut add_window = |i: usize, j: usize| {
                let span = &moves[i..j];
                if let Some(allowed) = &shared.window_symbols
                    && span.chars().any(|c| !allowed.contains(c))
                {
                    return; // another fish moves in it (WindowOptions::symbols)
                }

                // A window over the atomic block counts it as one move: not the same
                // claim as a plain window of that length, so it is told apart.
                let mut id = format!("{}|{}|{}", path.keys[i], path.keys[j], j - i);
                if block.is_some_and(|b| span.contains(b.token)) {
                    id.push_str("|atomic");
                }

                if !barren.contains(&id) && options.is_known_barren.as_ref().is_none_or(|known| !known(&id)) {
                    windows.push((i, j, id));
                }
            };

            let length = moves.len();
            if length >= 2
                && let Some(provider) = &options.windows
            {
                let mut listed: HashSet<(i32, i32)> = HashSet::new();
                for (start, end) in provider(&moves, &path.keys) {
                    if start >= 0 && end <= length as i32 && end - start >= 2 && listed.insert((start, end)) {
                        add_window(start as usize, end as usize);
                    }
                }
            } else if length >= 2 {
                let window = options.window as usize;
                let stride = options.stride as usize;
                let last = length.saturating_sub(window);
                let mut i = 0;
                while i <= last {
                    add_window(i, (i + window).min(length));
                    i += stride;
                }

                if !last.is_multiple_of(stride) {
                    add_window(last, length);
                }
            }

            // Windows are listed left to right; this is the order to search them in.
            let order: Vec<usize> = if options.order == WindowOrder::Spread {
                Self::spread_order(windows.len(), options.threads as usize)
            } else {
                (0..windows.len()).collect()
            };

            let found: Vec<Mutex<Option<String>>> = (0..windows.len()).map(|_| Mutex::new(None)).collect();
            let searched: Vec<AtomicBool> = (0..windows.len()).map(|_| AtomicBool::new(false)).collect();
            let nodes: Vec<AtomicI64> = (0..windows.len()).map(|_| AtomicI64::new(0)).collect();
            let next = AtomicUsize::new(0);
            {
                let base_moves: &str = &moves;
                let base_path: &Trajectory = &path;
                let windows = &windows;

                // The shortcuts found so far this round, spliced into a copy:
                // reported at once if it replays and is shorter than the last
                // report, so a run stopped mid-round keeps what it found.
                let report_found_so_far = || {
                    let Some(improved) = &options.improved else {
                        return;
                    };

                    let mut p = partial.lock().unwrap();
                    let mut candidate = base_moves.to_string();
                    let mut reach = usize::MAX;
                    for k in (0..windows.len()).rev() {
                        if let Some(shorter) = found[k].lock().unwrap().as_ref()
                            && windows[k].1 <= reach
                        {
                            candidate =
                                format!("{}{}{}", &candidate[..windows[k].0], shorter, &candidate[windows[k].1..]);
                            reach = windows[k].0;
                        }
                    }

                    if candidate.len() >= p.reported_length {
                        return;
                    }

                    if p.replay.is_none() {
                        p.replay = Some(Replayer::new(&shared).expect("the level loaded once already"));
                    }

                    let replayed = p.replay.as_mut().unwrap().run(&shared, &candidate);
                    if replayed.is_some_and(|r| r.ends_like(base_path)) {
                        p.reported_length = candidate.len();
                        if let Some(progress) = &options.progress {
                            progress(&format!("  found so far this pass: {} moves (saved)", full_length(&candidate)));
                        }

                        improved(&full(&candidate));
                        p.reported = Some(candidate);
                    }
                };

                let work = || {
                    let popped = contexts.lock().unwrap().pop();
                    let mut search = match popped {
                        Some(s) => s,
                        None => WindowSearch::new(&shared),
                    };

                    loop {
                        let n = next.fetch_add(1, Ordering::SeqCst);
                        if n >= order.len() {
                            break;
                        }

                        if out_of_time.is_some_and(|f| f()) {
                            break;
                        }

                        let k = order[n];
                        let (i, j, ref id) = windows[k];
                        let began = Instant::now();
                        let stop: Option<&dyn Fn() -> bool> = out_of_time.map(|f| f as &dyn Fn() -> bool);
                        let (shortcut, explored, stopped) = search.search(
                            &base_path.states[i],
                            &base_path.states[j],
                            (j - i) as i32 - 1,
                            options.node_limit,
                            stop,
                        );
                        nodes[k].store(explored, Ordering::SeqCst);
                        let has_shortcut = shortcut.is_some();
                        *found[k].lock().unwrap() = shortcut;
                        searched[k].store(!stopped, Ordering::SeqCst);
                        if let Some(done) = &options.window_done {
                            done(&WindowReport {
                                pass,
                                start: i as i32,
                                end: j as i32,
                                outcome: search.last_outcome,
                                bound: search.last_bound,
                                nodes: explored,
                                stored: search.last_stored,
                                seconds: began.elapsed().as_secs_f64(),
                                id: id.clone(),
                            });
                        }

                        if stopped {
                            break;
                        }

                        if has_shortcut {
                            report_found_so_far();
                        }
                    }

                    contexts.lock().unwrap().push(search);
                };

                let workers = (options.threads as usize).min(windows.len().max(1));
                if workers == 1 {
                    work();
                } else {
                    std::thread::scope(|scope| {
                        for t in 0..workers {
                            std::thread::Builder::new()
                                .name(format!("window worker {t}"))
                                .spawn_scoped(scope, work)
                                .expect("spawn a window worker");
                        }
                    });
                }
            }

            let found: Vec<Option<String>> = found.into_iter().map(|f| f.into_inner().unwrap()).collect();
            let mut searched_now = 0;
            for k in 0..windows.len() {
                if searched[k].load(Ordering::SeqCst) {
                    searched_now += 1;
                    total_nodes += nodes[k].load(Ordering::SeqCst);
                    if found[k].is_none() {
                        barren.insert(windows[k].2.clone());
                    }
                } else {
                    timed_out = true;
                }
            }

            searched_windows += searched_now;

            // Left to right, non-overlapping; spliced right to left so the
            // earlier indices stay put. Every splice is replayed before it is
            // kept: with identical items merged, the window ends in a room
            // that matches the target only up to which item is which.
            let mut chosen: Vec<usize> = Vec::new();
            let mut reach = 0;
            for k in 0..windows.len() {
                if found[k].is_some() && windows[k].0 >= reach {
                    chosen.push(k);
                    reach = windows[k].1;
                }
            }

            let mut spliced_now = 0;
            for &c in chosen.iter().rev() {
                let (i, j, ref id) = windows[c];
                let shorter = found[c].as_deref().unwrap();
                let candidate = format!("{}{}{}", &moves[..i], shorter, &moves[j..]);
                let replayed = match replay.run(&shared, &candidate) {
                    Some(r) if r.ends_like(&path) => r,
                    _ => {
                        barren.insert(id.clone());
                        continue;
                    }
                };

                if let Some(progress) = &options.progress {
                    progress(&format!(
                        "  [{i}..{j}] {} -> {} moves ({} total)",
                        j - i,
                        shorter.len(),
                        full_length(&candidate)
                    ));
                }

                moves = candidate;
                path = replayed;
                spliced_now += 1;
            }

            improved_windows += spliced_now;
            if let Some(progress) = &options.progress {
                progress(&format!(
                    "  pass {passes}: {} of {} new windows searched, {spliced_now} spliced, {} moves, {:.1} s",
                    n0(searched_now as i64),
                    n0(windows.len() as i64),
                    full_length(&moves),
                    stopwatch.elapsed().as_secs_f64()
                ));
            }

            {
                let mut p = partial.lock().unwrap();
                if spliced_now > 0
                    && (moves.len() < p.reported_length
                        || (moves.len() == p.reported_length && p.reported.as_deref() != Some(moves.as_str())))
                {
                    p.reported_length = moves.len();
                    p.reported = Some(moves.clone());
                    if let Some(improved) = &options.improved {
                        improved(&full(&moves));
                    }
                }
            }

            if timed_out || spliced_now == 0 {
                break;
            }

            passes += 1;
        }

        Ok(OptimizeResult {
            moves: full(&moves),
            original_length: original,
            passes,
            nodes_explored: total_nodes,
            windows_improved: improved_windows,
            windows_searched: searched_windows,
            timed_out,
        })
    }

    /// The [`WindowOrder::Spread`] order of `count` windows: `seeds` evenly
    /// spaced ones first, then always the middle of the widest run of windows
    /// not yet taken (the leftmost one on a tie). C# `internal`.
    pub fn spread_order(count: usize, seeds: usize) -> Vec<usize> {
        let count = count as i64;
        let mut result: Vec<usize> = Vec::with_capacity(count as usize);
        let mut taken = vec![false; count as usize];
        let mut points: Vec<i64> = vec![-1];
        let seeds = (seeds as i64).clamp(0, count);
        for k in 1..=seeds {
            let p = k * count / (seeds + 1);
            if !taken[p as usize] {
                taken[p as usize] = true;
                result.push(p as usize);
                points.push(p);
            }
        }

        points.push(count);
        points.sort();

        // Gaps between taken windows, widest first, then leftmost (a min-heap on
        // (-width, lo), as C#'s PriorityQueue; the priorities are all distinct).
        let mut gaps: BinaryHeap<std::cmp::Reverse<(i64, i64, i64)>> = BinaryHeap::new();
        for g in 0..points.len() - 1 {
            gaps.push(std::cmp::Reverse((-(points[g + 1] - points[g]), points[g], points[g + 1])));
        }

        while let Some(std::cmp::Reverse((_, lo, hi))) = gaps.pop() {
            if hi - lo < 2 {
                continue;
            }

            let mid = lo + (hi - lo) / 2;
            result.push(mid as usize);
            gaps.push(std::cmp::Reverse((-(mid - lo), lo, mid)));
            gaps.push(std::cmp::Reverse((-(hi - mid), mid, hi)));
        }

        result
    }

    /// The window bound's estimate of the moves between two rooms, for tests
    /// that check it never overestimates (C# `internal Estimator`).
    #[doc(hidden)]
    pub fn estimator(
        &self,
        options: Option<&WindowOptions>,
    ) -> Result<impl FnMut(&RoomSnapshot, &RoomSnapshot) -> i32 + use<>, WindowError> {
        let default = WindowOptions::default();
        let shared = Arc::new(Shared::new(&self.level, self.reduction_or_computed()?, options.unwrap_or(&default))?);
        let mut search = WindowSearch::new(&shared);
        Ok(move |from: &RoomSnapshot, to: &RoomSnapshot| search.estimate(from, to))
    }

    /// One window's search on its own: the shortest path of at most `limit`
    /// moves from `from` to `to`, or `None` - for tests that pin the search
    /// itself (C# `internal Shortcut`).
    #[doc(hidden)]
    pub fn shortcut(
        &self,
        from: &RoomSnapshot,
        to: &RoomSnapshot,
        limit: i32,
        options: Option<&WindowOptions>,
        node_limit: i64,
    ) -> Result<Option<String>, WindowError> {
        let default = WindowOptions::default();
        let shared = Arc::new(Shared::new(&self.level, self.reduction_or_computed()?, options.unwrap_or(&default))?);
        Ok(WindowSearch::new(&shared).search(from, to, limit, node_limit, None).0)
    }

    /// The ladder experiment (solver/docs/030). For each start `i`, the windows
    /// `[i, i + W]` for W = `window`, + `grow`... up to `max_window`, searched
    /// twice: fresh, one A* per window, as `improve --grow` does; and
    /// incrementally, on one table. Each stops at its first shortcut or limit. A
    /// fresh window's per-window limits apply to it alone; the ladder's to the
    /// whole ladder. With `store_pruned`, the ladder also stores the children a
    /// rung leaves out, so no node is expanded twice, at the cost of a bigger table.
    pub fn ladder(
        &self,
        moves: &str,
        starts: &[i32],
        window: i32,
        grow: i32,
        max_window: i32,
        options: &WindowOptions,
        done: Option<LadderDoneFn>,
        store_pruned: bool,
    ) -> Result<Vec<LadderStart>, WindowError> {
        at_least("window", window, 2)?;
        at_least("grow", grow, 1)?;
        let reduction = self.reduction_or_verified(moves)?;
        let shared = Arc::new(Shared::new(&self.level, reduction, options)?);
        let path = Replayer::new(&shared)?.run(&shared, moves).ok_or_else(|| self.not_valid())?;

        let results: Vec<Mutex<Option<LadderStart>>> = (0..starts.len()).map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        let work = || {
            let mut search = WindowSearch::new(&shared);
            loop {
                let n = next.fetch_add(1, Ordering::SeqCst);
                if n >= starts.len() {
                    break;
                }

                let i = starts[n] as usize;
                let mut sizes: Vec<usize> = Vec::new();
                let mut w = window as i64;
                while w <= max_window as i64 && i as i64 + w <= moves.len() as i64 {
                    sizes.push(w as usize);
                    w += grow as i64;
                }

                let mut fresh: Vec<LadderRung> = Vec::new();
                for &w in &sizes {
                    let began = ThreadClock::now();
                    let (shortcut, nodes, _) =
                        search.search(&path.states[i], &path.states[i + w], w as i32 - 1, options.node_limit, None);
                    fresh.push(LadderRung {
                        window: w as i32,
                        outcome: search.last_outcome,
                        bound: search.last_bound,
                        shortcut,
                        expanded: nodes,
                        skipped: 0,
                        rescored: 0,
                        stored: search.last_stored,
                        seconds: (ThreadClock::now() - began) as f64 / 1e7,
                    });
                    if search.last_outcome != WindowOutcome::NoShortcut {
                        break;
                    }
                }

                let targets: Vec<&RoomSnapshot> = sizes.iter().map(|&w| &path.states[i + w]).collect();
                let limits: Vec<i32> = sizes.iter().map(|&w| w as i32 - 1).collect();
                let incremental = search.ladder(&path.states[i], &targets, &limits, options.node_limit, store_pruned);
                let result = LadderStart { start: i as i32, fresh, incremental };
                if let Some(done) = &done {
                    done(&result);
                }

                *results[n].lock().unwrap() = Some(result);
            }
        };

        let workers = (options.threads.max(1) as usize).min(starts.len().max(1));
        std::thread::scope(|scope| {
            for t in 0..workers {
                std::thread::Builder::new()
                    .name(format!("ladder worker {t}"))
                    .spawn_scoped(scope, work)
                    .expect("spawn a ladder worker");
            }
        });

        Ok(results.into_iter().map(|r| r.into_inner().unwrap().unwrap()).collect())
    }
}

/// What `ReportFoundSoFar` and the end of a round share (C#'s captured locals
/// `reportedLength`, `reported`, `partialReplay`, under the `partial` lock).
struct Partial {
    reported_length: usize,
    reported: Option<String>,
    replay: Option<Replayer>,
}
