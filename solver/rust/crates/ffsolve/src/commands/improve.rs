//! `ffsolve improve <level>` (Program.cs `Improve`): shortens a known solution
//! by re-solving windows of it (the window optimiser), plain or `--deep`
//! (solver/docs/032: windows only around the sites where the solution differs
//! from the game's original). Same options, defaults, console text, `--state`
//! and `--window-log` formats as C#, so a state file written by either tool
//! resumes in the other. The rounds go to docs/window-results.csv exactly when
//! C# records them; ff1-results.csv is not written (solver/docs/042).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ff_physics::{Corpus, Level, Room, SolutionValidator};
use ff_search::memory_status::MemoryStatus;
use ff_search::site_scheduler::SiteJob;
use ff_search::solution_diff::SolutionDiff;
use ff_search::tutorial::Tutorial;
use ff_search::window_optimizer::{
    AtomicBlock, ContainsBlockedFn, KnownBarrenFn, KnownLength, OptimizeResult, SiteClimbOptions, SitesFn, StartedFn,
    TextFn, WindowDoneFn, WindowHeuristic, WindowOptimizer, WindowOptions, WindowOrder, WindowOutcome, WindowReport,
};

use crate::cli::{
    CommandResult, NEWLINE, has_flag, pad_left, pad_right, parse_double, parse_int, parse_long, read_all_text,
    read_saved_moves, solution_file_text, take_option,
};
use crate::commands::solve::{needs_layers, processor_count};
use crate::deep_run::DeepRun;
use crate::format::{cs_round, custom, fixed, n0};
use crate::grow_policy::GrowPolicy;
use crate::known_window::KnownWindow;
use crate::results_file::lines;
use crate::window_results::{WindowResults, WindowRound};
use crate::{errln, outln};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// What the C# callbacks guard with `lock (logLock)`.
#[derive(Default)]
struct Book {
    known: HashMap<String, KnownWindow>,
    /// This size's windows, by id, for window-results.csv.
    outcomes: HashMap<String, String>,
    /// This size's windows stopped by a per-window limit.
    limited_windows: Vec<String>,
    known_at_size: i32,
    deep_largest: i32,
    deep_limited: i32,
    deep_shortcuts: i32,
    log_writer: Option<File>,
    state_writer: Option<File>,
}

/// Everything the optimiser's callbacks share (C#'s captured locals).
struct Run {
    book: Mutex<Book>,
    policy: GrowPolicy,
    deep_run: DeepRun,
    limited_at_size: AtomicBool,
    size: AtomicI32,
    name: String,
    deep: bool,
    /// `--own-length`: windows of any length, each on a budget of its own.
    own_length: bool,
    per_start: bool,
    quiet: bool,
    grow: i32,
    node_limit: i64,
    window_seconds: i32,
    window_bytes: i64,
    /// `--window-memory` in GB as given (or the auto split), for window-results.csv.
    window_gb: f64,
    heuristic_text: String,
    digits: usize,
}

impl Run {
    /// `[start..end]` padded to the solution's length, so the columns after it line up.
    fn span(&self, start: i32, end: i32) -> String {
        format!("[{}..{}]", pad_left(&start.to_string(), self.digits), pad_left(&end.to_string(), self.digits))
    }

    fn is_known_barren(&self, id: &str) -> bool {
        if self.per_start && self.policy.skips(id) {
            self.book.lock().unwrap().outcomes.insert(id.to_string(), "blocked".to_string()); // its start hit a limit at a smaller size
            return true;
        }

        let mut book = self.book.lock().unwrap();
        let Some(k) = book.known.get(id).cloned() else {
            return false;
        };
        if !k.covers(self.node_limit, self.window_seconds, self.window_bytes, &self.heuristic_text) {
            return false;
        }

        book.outcomes.insert(id.to_string(), k.outcome.clone());
        book.known_at_size += 1;
        drop(book);

        if k.outcome != "none" {
            if self.per_start {
                self.policy.limited(id);
            }

            if self.deep {
                self.deep_run.block(id);
            }

            self.limited_at_size.store(true, Ordering::SeqCst); // a limit was hit at this size, in an earlier run
            self.book
                .lock()
                .unwrap()
                .limited_windows
                .push(format!("{} at bound {}/{} (an earlier run)", k.outcome, k.bound, k.length));
        }

        true
    }

    fn window_done(&self, r: &WindowReport) {
        let outcome = KnownWindow::name(r.outcome);
        let size = self.size.load(Ordering::SeqCst);
        {
            let mut book = self.book.lock().unwrap();
            book.outcomes.insert(r.id.clone(), outcome.to_string());
            if self.deep {
                book.deep_largest = book.deep_largest.max(r.length());
                book.deep_limited += i32::from(r.hit_limit());
                book.deep_shortcuts += i32::from(r.outcome == WindowOutcome::Shortcut);
            }
        }

        if r.hit_limit() {
            self.limited_at_size.store(true, Ordering::SeqCst);
            if self.per_start {
                self.policy.limited(&r.id);
            }

            if self.deep {
                self.deep_run.block(&r.id);
            }

            let place = format!("{} {outcome} at bound {}/{}", self.span(r.start, r.end), r.bound, r.length());
            let mut book = self.book.lock().unwrap();
            book.limited_windows.push(place.clone());
            if !self.quiet && (self.deep || self.grow > 0) {
                if self.deep {
                    outln!("  window {place}: this site grows no further; the others go on");
                } else if self.per_start {
                    outln!("  window {place}: this start grows no further; the others go on");
                } else {
                    outln!(
                        "  window {place}: the other windows of size {size} still run; size {} will not start",
                        size + self.grow
                    );
                }
            }
        }

        let mut book = self.book.lock().unwrap();
        if book.log_writer.is_some() {
            outln!(
                "    {} {} bound {}/{} {} nodes {} stored {} s",
                self.span(r.start, r.end),
                pad_right(outcome, 12),
                pad_left(&r.bound.to_string(), 3),
                pad_right(&r.length().to_string(), 3),
                pad_left(&n0(r.nodes), 13),
                pad_left(&n0(r.stored as i64), 13),
                pad_left(&fixed(r.seconds, 1), 8)
            );
            let line = format!(
                "{};{};{};{};{};{};{outcome};{};{};{};{}{NEWLINE}",
                self.name,
                if self.deep || self.own_length { r.length() } else { size },
                r.pass,
                r.start,
                r.end,
                r.length(),
                r.bound,
                r.nodes,
                r.stored,
                fixed(r.seconds, 2)
            );
            // C#'s AutoFlush StreamWriter throws on an I/O error; so does this.
            book.log_writer.as_mut().unwrap().write_all(line.as_bytes()).expect("writing --window-log");
        }

        // A deep run keeps them in memory even without --state: after a
        // splice every group climbs again from the start pad past them.
        if (book.state_writer.is_some() || self.deep)
            && !matches!(r.outcome, WindowOutcome::Stopped | WindowOutcome::Shortcut)
        {
            let k = KnownWindow {
                id: r.id.clone(),
                outcome: outcome.to_string(),
                bound: r.bound,
                length: r.length(),
                nodes: r.nodes,
                // With --own-length a window stopped by its budget used all of it.
                node_limit: if self.own_length && r.outcome == WindowOutcome::NodeLimit {
                    r.nodes
                } else {
                    self.node_limit
                },
                window_seconds: self.window_seconds,
                window_bytes: self.window_bytes,
                heuristic: self.heuristic_text.clone(),
            };
            if let Some(w) = book.state_writer.as_mut() {
                write!(w, "{}{NEWLINE}", k.to_line()).expect("writing --state");
            }
            book.known.insert(r.id.clone(), k);
        }
    }
}

/// Opens a CSV for appending (C# `new StreamWriter(path, append: true)`),
/// writing `header` first if the file is new or empty.
fn open_append(path: &str, header: &str) -> std::io::Result<File> {
    let fresh = std::fs::metadata(path).map_or(true, |m| m.len() == 0);
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    if fresh {
        write!(file, "{header}{NEWLINE}")?;
    }

    Ok(file)
}

/// What `--own-length` can skip of a window in the state file, or `None`: another
/// limit or bound than now may get further.
fn known_length(k: &KnownWindow, window_seconds: i32, window_bytes: i64, heuristic: &str) -> Option<KnownLength> {
    let spent = match k.outcome.as_str() {
        "none" => None,
        "node-limit" if k.heuristic == heuristic => Some(k.node_limit),
        "memory-limit" | "window-time" if k.covers(i64::MAX, window_seconds, window_bytes, heuristic) => Some(i64::MAX),
        _ => return None,
    };
    Some(KnownLength { id: k.id.clone(), spent })
}

fn solves(level: &Arc<Level>, moves: &str) -> bool {
    Room::new(Arc::clone(level)).is_ok_and(|mut room| SolutionValidator::validate(&mut room, moves).solved)
}

pub(crate) fn improve(corpus: &Corpus, args: &[String]) -> CommandResult {
    if args.len() < 2 {
        errln!("improve needs a level name");
        return Ok(2);
    }

    let name = args[1].clone();
    if Tutorial::of(&name).is_some() {
        errln!("{}", needs_layers(&name));
        return Ok(2);
    }

    // --deep (solver/docs/032) searches only around the sites where the solution
    // already differs from the game's original, as big as memory allows: by
    // default 2 threads, no node limit, and the memory left free split between them.
    let deep = has_flag(args, "--deep");

    // --own-length (solver/docs/058): every start finds the length of its window
    // by itself, on a budget of nodes that grows up to --nodes.
    let own_length = has_flag(args, "--own-length");
    if own_length {
        let other = ["--deep", "--grow-per-start"].into_iter().find(|f| has_flag(args, f)).or_else(|| {
            ["--window", "--stride", "--grow", "--max-window", "--order", "--symbols", "--atomic", "--atomic-touch"]
                .into_iter()
                .find(|o| take_option(args, o).is_some())
        });
        if let Some(other) = other {
            errln!("--own-length does not combine with {other}");
            return Ok(2);
        }
    }

    let idle = match take_option(args, "--idle") {
        None => 0,
        Some(text) => match parse_int(text) {
            Some(s) if s > 0 && own_length => s,
            _ => {
                errln!("--idle takes a number of seconds, and only with --own-length");
                return Ok(2);
            }
        },
    };

    let window = take_option(args, "--window").and_then(parse_int).unwrap_or(16);
    let stride_text = take_option(args, "--stride");
    let node_limit = match take_option(args, "--nodes").and_then(parse_long) {
        Some(n) => {
            if n <= 0 {
                i64::MAX
            } else {
                n
            }
        }
        None => {
            if deep {
                i64::MAX
            } else {
                2_000_000
            }
        }
    };
    let threads = take_option(args, "--threads")
        .and_then(parse_int)
        .map_or_else(|| if deep { 2 } else { processor_count() }, |t| t.max(1));
    let seconds = take_option(args, "--seconds").and_then(parse_int).unwrap_or(0);
    let window_seconds = take_option(args, "--window-seconds").and_then(parse_int).map_or(0, |s| s.max(0));
    let window_memory_text = take_option(args, "--window-memory");
    let mut window_gb = parse_double(window_memory_text).unwrap_or(0.0);
    let auto_memory = window_memory_text == Some("auto") || (deep && window_memory_text.is_none());
    if auto_memory {
        // What is free now, less a quarter for the rest of the machine, per worker.
        window_gb = 0.75 * MemoryStatus::available_physical_bytes() as f64 / threads as f64 / GIB;
    }

    let window_bytes = if window_gb > 0.0 { (window_gb * GIB) as i64 } else { i64::MAX };
    let grow = take_option(args, "--grow").and_then(parse_int).map_or(if deep { 4 } else { 0 }, |g| g.max(0));
    let pad0 = take_option(args, "--pad").and_then(parse_int).map_or(0, |p| p.max(0));
    let sites_text = take_option(args, "--sites");
    let reference_file = take_option(args, "--reference");

    // Growing by N, a stride of N loses nothing: every window of the last size
    // lies inside a window of this size that starts on the stride, so each
    // round covers all of the round before at a quarter of the windows (N = 4).
    let stride = stride_text.and_then(parse_int).map_or(if grow > 0 { grow } else { 1 }, |s| s.max(1));
    let max_window = take_option(args, "--max-window").and_then(parse_int).unwrap_or(i32::MAX);
    let order_text = take_option(args, "--order").unwrap_or("sequential");
    let heuristic_text = take_option(args, "--heuristic").unwrap_or("full").to_string();
    let merge_identical = !has_flag(args, "--no-merge");
    let skip_reversals = !has_flag(args, "--no-skip-reversals");
    let out_path = take_option(args, "--out").map(str::to_string);
    let window_log = take_option(args, "--window-log");
    let state_path = take_option(args, "--state");
    let resume = has_flag(args, "--resume");
    // A deep run covers only parts of the solution; window-results.csv's columns
    // assume a round covers all of it. The window log holds every deep window.
    let mut record_windows = !deep && !own_length && !has_flag(args, "--no-window-record");
    let quiet = has_flag(args, "--quiet");
    let per_start = !deep && grow > 0 && has_flag(args, "--grow-per-start");
    // --symbols: windows only where these fish alone move, searched with only
    // their moves (windoze: udlrUDLR leaves the bonus window's part alone).
    let only_symbols = take_option(args, "--symbols");
    if only_symbols.is_some() && deep {
        errln!("--symbols does not combine with --deep");
        return Ok(2);
    }

    // --atomic: the one stretch of moves using only these symbols is played as
    // one move, started by a blocked push of fish model P touching model T
    // (windoze: the extra couple's part, after the big fish bumps the window).
    let atomic_symbols = take_option(args, "--atomic");
    let atomic_touch = take_option(args, "--atomic-touch");
    let (mut atomic_pusher, mut atomic_touched) = (-1i32, -1i32);
    if atomic_symbols.is_some() || atomic_touch.is_some() {
        let parts: Vec<&str> = atomic_touch.unwrap_or("").split(':').collect();
        let parsed = if parts.len() == 2 { parse_int(parts[0]).zip(parse_int(parts[1])) } else { None };
        match parsed {
            Some((p, t)) if !deep && atomic_symbols.is_some_and(|s| !s.is_empty()) => {
                (atomic_pusher, atomic_touched) = (p, t);
            }
            _ => {
                errln!("--atomic S needs --atomic-touch P:T (model numbers), and does not combine with --deep");
                return Ok(2);
            }
        }
    }

    // Windows-results rows assume a round covers the whole solution as plain
    // windows; --symbols covers only part of it, --atomic counts a block as one.
    record_windows &= only_symbols.is_none() && atomic_symbols.is_none();

    let order = match order_text {
        "spread" => WindowOrder::Spread,
        "sequential" => WindowOrder::Sequential,
        _ => {
            errln!("--order must be spread or sequential (got '{order_text}')");
            return Ok(2);
        }
    };

    let heuristic = match heuristic_text.as_str() {
        "full" => WindowHeuristic::WallsAndItems,
        "walls" => WindowHeuristic::Walls,
        "manhattan" => WindowHeuristic::Manhattan,
        _ => {
            errln!("--heuristic must be full, walls or manhattan (got '{heuristic_text}')");
            return Ok(2);
        }
    };

    let level = Arc::new(corpus.load_level(&name)?);

    // --resume picks up the best solution a stopped run left in --out.
    let mut moves = take_option(args, "--moves").unwrap_or("").to_string();
    let mut source = if moves.is_empty() { "legacy/solution".to_string() } else { "--moves".to_string() };
    let resumed = match &out_path {
        Some(out) if resume && std::path::Path::new(out).is_file() => {
            read_saved_moves(&read_all_text(out)?).filter(|saved| !saved.is_empty() && solves(&level, saved))
        }
        _ => None,
    };
    if let Some(saved) = resumed {
        moves = saved;
        source = out_path.clone().unwrap();
    } else if moves.is_empty() {
        match corpus.try_read_solution(&name) {
            Some(m) => moves = m,
            None => {
                errln!("no solution to improve for {name} - pass --moves");
                return Ok(2);
            }
        }
    }

    let length = moves.chars().count() as i32;
    if let Some(symbols) = only_symbols {
        let probe = Room::new(Arc::clone(&level))?;
        let mut level_symbols = vec!['\0'; probe.move_symbol_count()];
        let count = probe.get_move_symbols(&mut level_symbols);
        let of_level: String = level_symbols[..count].iter().collect();
        if symbols.is_empty() || symbols.chars().any(|c| !of_level.contains(c)) {
            errln!("--symbols must be move symbols of {name} ({of_level}), got '{symbols}'");
            return Ok(2);
        }
    }

    let mut atomic: Option<AtomicBlock> = None;
    if let Some(symbols) = atomic_symbols {
        // The block: the one maximal run of moves in these symbols.
        let chars: Vec<char> = moves.chars().collect();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for i in 0..chars.len() {
            if symbols.contains(chars[i]) && (i == 0 || !symbols.contains(chars[i - 1])) {
                let mut end = i;
                while end < chars.len() && symbols.contains(chars[end]) {
                    end += 1;
                }

                runs.push((i, end - i));
            }
        }

        let models = level.models.len() as i32;
        if runs.len() != 1
            || atomic_pusher < 0
            || atomic_pusher >= models
            || atomic_touched < 0
            || atomic_touched >= models
        {
            errln!(
                "--atomic: the solution must hold exactly one stretch of '{symbols}' moves (it holds {}), and P:T must be models of {name}",
                runs.len()
            );
            return Ok(2);
        }

        let block: String = chars[runs[0].0..runs[0].0 + runs[0].1].iter().collect();
        atomic = Some(AtomicBlock::new(block, '#', atomic_pusher as usize, atomic_touched as usize));
    }

    // --deep: the sites are where this solution differs from the reference (the
    // game's original by default), or the --sites spans of this starting solution,
    // which DeepRun::map_sites carries through every splice.
    let start_moves = moves.clone();
    let mut reference: Option<String> = None;
    let mut reference_source = String::new();
    let mut manual_sites: Option<Vec<(i32, i32)>> = None;
    let mut site_count = 0usize;
    if deep {
        if let Some(text) = sites_text {
            match DeepRun::parse_sites(text, length) {
                Ok(sites) => {
                    site_count = sites.len();
                    manual_sites = Some(sites);
                }
                Err(e) => {
                    errln!("{e}");
                    return Ok(2);
                }
            }

            reference_source = "--sites".to_string();
        } else {
            let old = Corpus::ORIGINAL_SOLUTIONS_FOLDER;
            if let Some(file) = reference_file {
                reference =
                    Some(read_saved_moves(&read_all_text(file)?).ok_or_else(|| format!("{file}: no saved_moves"))?);
                reference_source = file.to_string();
            } else if let Some(original) = corpus.try_read_original_solution(&name) {
                // Without an old/ file this is legacy/solution itself: no sites,
                // unless --moves or --resume started from something else.
                reference = Some(original);
                reference_source = if corpus.solutions_dir().join(old).join(format!("{name}.lua")).is_file() {
                    format!("legacy/solution/{old}/{name}.lua")
                } else {
                    format!("legacy/solution/{name}.lua (no {old}/ original)")
                };
            }

            if let Some(reference) = &reference {
                match SolutionDiff::sites(&level, &moves, reference) {
                    Ok(sites) => site_count = sites.len(),
                    Err(e) if e.param_name().is_some() => {
                        let at = if e.param_name() == Some("reference") { &reference_source } else { &source };
                        errln!("--deep: {e} ({at})");
                        return Ok(2);
                    }
                    Err(e) => return Err(e.into()),
                }
            }

            if site_count == 0 {
                if reference.is_none() {
                    errln!(
                        "--deep: {name} has no reference to find sites against (no legacy/solution/{old}/{name}.lua) - pass --reference FILE.lua or --sites a-b,c-d"
                    );
                } else {
                    errln!(
                        "--deep: {name}'s solution plays the same states as {reference_source}, so there are no sites - pass --sites a-b,c-d (or --reference FILE.lua)"
                    );
                }
                return Ok(2);
            }
        }
    }

    let gb_text = custom(window_gb, 0, 2);
    if deep {
        outln!(
            "{name}: {length} moves (from {source}), deep: each site from pad {pad0}, growing by {} per side{}, {heuristic_text} bound, {threads} thread(s){}{}{} per window{}{}{}; {site_count} site(s) {}",
            (grow / 2).max(1),
            if max_window < i32::MAX { format!(" up to window {max_window}") } else { String::new() },
            if node_limit < i64::MAX { format!(", {} nodes", n0(node_limit)) } else { ", no node limit".to_string() },
            if window_seconds > 0 { format!(", {window_seconds} s") } else { String::new() },
            if window_bytes < i64::MAX {
                format!(", {gb_text} GB{}", if auto_memory { " (auto)" } else { "" })
            } else {
                ", no memory limit".to_string()
            },
            if seconds > 0 { format!(", {seconds} s in all") } else { String::new() },
            if merge_identical { "" } else { ", identical items kept apart" },
            if skip_reversals { "" } else { ", no reversal skip" },
            if manual_sites.is_some() { "from --sites".to_string() } else { format!("against {reference_source}") }
        );
    } else if own_length {
        outln!(
            "{name}: {length} moves (from {source}), windows of their own length, {heuristic_text} bound, {threads} thread(s), {}{}{} per window{}{}{}{}",
            if node_limit < i64::MAX { format!("up to {} nodes", n0(node_limit)) } else { "no node limit".to_string() },
            if window_seconds > 0 { format!(", {window_seconds} s") } else { String::new() },
            if window_bytes < i64::MAX { format!(", {gb_text} GB") } else { String::new() },
            if idle > 0 { format!(", until {idle} s bring nothing more") } else { String::new() },
            if seconds > 0 { format!(", {seconds} s in all") } else { String::new() },
            if merge_identical { "" } else { ", identical items kept apart" },
            if skip_reversals { "" } else { ", no reversal skip" }
        );
    } else {
        let order_name = match order {
            WindowOrder::Spread => "spread",
            WindowOrder::Sequential => "sequential",
        };
        outln!(
            "{name}: {length} moves (from {source}), window {window}{}, stride {stride}, {order_name} order, {heuristic_text} bound, {threads} thread(s){}{}{}{}{}{}{}{}{}{}",
            if grow > 0 {
                format!(
                    " growing by {grow}{}",
                    if max_window < i32::MAX { format!(" up to {max_window}") } else { String::new() }
                )
            } else {
                String::new()
            },
            if node_limit < i64::MAX { format!(", {} nodes", n0(node_limit)) } else { String::new() },
            if window_seconds > 0 { format!(", {window_seconds} s") } else { String::new() },
            if window_bytes < i64::MAX { format!(", {gb_text} GB") } else { String::new() },
            if node_limit < i64::MAX || window_seconds > 0 || window_bytes < i64::MAX { " per window" } else { "" },
            if seconds > 0 { format!(", {seconds} s in all") } else { String::new() },
            if merge_identical { "" } else { ", identical items kept apart" },
            if skip_reversals { "" } else { ", no reversal skip" },
            if per_start { ", each start grows until it hits a limit" } else { "" },
            only_symbols.map_or(String::new(), |s| format!(", only windows moving {s}")),
            atomic.as_ref().map_or(String::new(), |a| format!(
                ", the {} '{}' moves kept as one",
                a.moves.chars().count(),
                atomic_symbols.unwrap_or("")
            ))
        );
    }

    // Only a replayed solution is ever written, so a run stopped at any point
    // leaves a valid file behind.
    let save = {
        let level = Arc::clone(&level);
        let out_path = out_path.clone();
        move |improved: &str| {
            if let Some(path) = &out_path
                && solves(&level, improved)
            {
                std::fs::write(path, solution_file_text(improved)).expect("writing --out");
            }
        }
    };

    // --state: every window searched, kept across runs. A window ruled out,
    // or stopped by a limit no smaller than the current one, is skipped when
    // the run is started again. A window the run itself stopped is not kept.
    let mut book = Book::default();
    if let Some(path) = state_path {
        if std::path::Path::new(path).is_file() {
            for line in lines(&read_all_text(path)?).skip(1) {
                if let Some(k) = KnownWindow::parse(line) {
                    book.known.insert(k.id.clone(), k);
                }
            }

            outln!("{} window(s) known from {path}", n0(book.known.len() as i64));
        }

        book.state_writer = Some(open_append(path, KnownWindow::HEADER)?);
    }

    // One line per window, to the console and appended to --window-log as CSV:
    // how far each search got, so the limits can be set from what the windows
    // actually needed. Workers report concurrently, so the writes are locked.
    if let Some(path) = window_log {
        book.log_writer =
            Some(open_append(path, "level;window;pass;start;end;length;outcome;bound;nodes;stored;seconds")?);
    }

    let run = Arc::new(Run {
        book: Mutex::new(book),
        policy: GrowPolicy::new(),
        deep_run: DeepRun::new(),
        limited_at_size: AtomicBool::new(false),
        size: AtomicI32::new(window),
        name: name.clone(),
        deep,
        own_length,
        per_start,
        quiet,
        grow,
        node_limit,
        window_seconds,
        window_bytes,
        window_gb,
        heuristic_text: heuristic_text.clone(),
        digits: length.to_string().len().max(1),
    });

    // --deep: the windows that hit a per-window limit, now or in an earlier run
    // (--state). A group whose window contains one grows no further.
    if deep {
        let book = run.book.lock().unwrap();
        for k in book.known.values() {
            if k.outcome != "none" && k.covers(node_limit, window_seconds, window_bytes, &heuristic_text) {
                run.deep_run.block(&k.id);
            }
        }
    }

    let known_barren: KnownBarrenFn = {
        let run = Arc::clone(&run);
        Arc::new(move |id: &str| run.is_known_barren(id))
    };
    let window_done: WindowDoneFn = {
        let run = Arc::clone(&run);
        Arc::new(move |r: &WindowReport| run.window_done(r))
    };
    let progress: Option<TextFn> = if quiet { None } else { Some(Arc::new(|line: &str| outln!("{line}"))) };
    let improved: TextFn = Arc::new(save);

    let optimizer = WindowOptimizer::new(Arc::clone(&level), None);
    let sw = Instant::now();
    let original = length;
    let mut total_nodes: i64 = 0;
    let (mut total_searched, mut total_improved, mut total_passes) = (0i32, 0i32, 0i32);
    let mut timed_out = false;
    let mut stop_reason = String::new();
    let window_time_limit = if window_seconds > 0 { Some(Duration::from_secs(window_seconds as u64)) } else { None };
    let window_memory_limit = if window_bytes < i64::MAX { Some(window_bytes) } else { None };

    // --deep: each group of sites climbs on its own (SiteScheduler): a window
    // that holds nothing makes the next, wider one available at once, a window
    // that hits a limit ends its group, and a free worker takes the shortest
    // window available, so no worker waits for a slow window of another site.
    let pad_step = (grow / 2).max(1);
    if deep {
        let sites: SitesFn = {
            let level = Arc::clone(&level);
            let start_moves = start_moves.clone();
            let reference = reference.clone();
            let manual_sites = manual_sites.clone();
            Arc::new(move |current: &str| match &manual_sites {
                Some(manual) => {
                    let diff = SolutionDiff::diff(&level, current, &start_moves).unwrap_or_else(|e| panic!("{e}"));
                    DeepRun::map_sites(&diff, manual, current.chars().count() as i32)
                }
                None => SolutionDiff::sites(&level, current, reference.as_deref().unwrap())
                    .unwrap_or_else(|e| panic!("{e}"))
                    .into_iter()
                    .map(|(s, e)| (s as i32, e as i32))
                    .collect(),
            })
        };
        let contains_blocked: ContainsBlockedFn = {
            let run = Arc::clone(&run);
            Arc::new(move |keys: &[String]| run.deep_run.contains_blocked(keys))
        };
        let started: Option<StartedFn> = if quiet {
            None
        } else {
            let run = Arc::clone(&run);
            Some(Arc::new(move |job: &SiteJob| {
                outln!("  start {} {} ({}, pad {})", run.span(job.start, job.end), job.length(), job.label(), job.pad);
            }))
        };

        let result = optimizer.optimize_sites(
            &moves,
            &WindowOptions {
                node_limit,
                threads,
                heuristic,
                time_limit: if seconds > 0 { Some(Duration::from_secs(seconds as u64)) } else { None },
                window_time_limit,
                window_memory_limit,
                is_known_barren: Some(Arc::clone(&known_barren)),
                merge_identical_items: merge_identical,
                skip_reversals,
                progress: progress.clone(),
                improved: Some(Arc::clone(&improved)),
                window_done: Some(Arc::clone(&window_done)),
                ..WindowOptions::default()
            },
            &SiteClimbOptions {
                sites,
                start_pad: pad0,
                pad_step,
                max_window,
                contains_blocked: Some(contains_blocked),
                started,
                log: Some(Arc::new(|line: &str| outln!("{line}"))),
            },
        )?;

        moves = result.moves.clone();
        total_nodes += result.nodes_explored;
        total_searched += result.windows_searched;
        total_improved += result.windows_improved;
        total_passes += result.passes;
        timed_out = result.timed_out;

        // window-results.csv's rounds each cover the whole solution; a deep run
        // covers only the sites, so it gets one row of its own, stride 0, which
        // the levels sheet keeps out of "covered" and "complete up to".
        let (deep_largest, deep_limited, deep_shortcuts) = {
            let book = run.book.lock().unwrap();
            (book.deep_largest, book.deep_limited, book.deep_shortcuts)
        };
        if deep_largest > 0 && !has_flag(args, "--no-window-record") && !has_flag(args, "--no-record") {
            let warning = WindowResults::record(
                corpus,
                [WindowRound::new(
                    name.as_str(),
                    deep_largest,
                    0,
                    heuristic_text.as_str(),
                    original,
                    moves.chars().count() as i32,
                    result.windows_searched,
                    (result.windows_searched - deep_shortcuts - deep_limited).max(0),
                    deep_shortcuts,
                    Some(deep_limited),
                    0,
                    None,
                    if node_limit == i64::MAX { None } else { Some(node_limit) },
                    if window_seconds > 0 { Some(window_seconds) } else { None },
                    if window_bytes == i64::MAX { None } else { Some(cs_round(window_gb, 2)) },
                    result.nodes_explored,
                    cs_round(sw.elapsed().as_secs_f64(), 1),
                    if result.timed_out { "deep, run time limit" } else { "deep" },
                    crate::results_file::today_utc(),
                )],
            )?;
            if let Some(warning) = warning {
                errln!("warning: {warning}");
            }
        }
    } else if own_length {
        // Taken out first: the callbacks lock the book.
        let earlier: Vec<KnownLength> = {
            let book = run.book.lock().unwrap();
            book.known.values().filter_map(|k| known_length(k, window_seconds, window_bytes, &heuristic_text)).collect()
        };
        let result = optimizer.optimize_own_length(
            &moves,
            &WindowOptions {
                node_limit,
                threads,
                heuristic,
                time_limit: if seconds > 0 { Some(Duration::from_secs(seconds as u64)) } else { None },
                idle_limit: if idle > 0 { Some(Duration::from_secs(idle as u64)) } else { None },
                window_time_limit,
                window_memory_limit,
                merge_identical_items: merge_identical,
                skip_reversals,
                progress: progress.clone(),
                improved: Some(Arc::clone(&improved)),
                window_done: Some(Arc::clone(&window_done)),
                ..WindowOptions::default()
            },
            earlier,
        )?;

        moves = result.moves.clone();
        total_nodes += result.nodes_explored;
        total_searched += result.windows_searched;
        total_improved += result.windows_improved;
        total_passes += result.passes;
        timed_out = result.timed_out;
    } else {
        loop {
            let remaining = if seconds > 0 {
                let left = seconds as f64 - sw.elapsed().as_secs_f64();
                if left <= 0.0 {
                    timed_out = true;
                    break;
                }
                Some(Duration::from_secs_f64(left))
            } else {
                None
            };

            run.limited_at_size.store(false, Ordering::SeqCst);
            let size = run.size.load(Ordering::SeqCst);
            let known_any = {
                let mut book = run.book.lock().unwrap();
                book.limited_windows.clear();
                book.outcomes.clear();
                book.known_at_size = 0;
                !book.known.is_empty() || book.state_writer.is_some()
            };
            run.policy.next_size();
            let size_from = moves.chars().count() as i32;
            let size_start = sw.elapsed();
            if grow > 0 {
                outln!("--- window {size} from {size_from} moves, {} s so far", fixed(sw.elapsed().as_secs_f64(), 0));
            }

            let result = optimizer.optimize(
                &moves,
                &WindowOptions {
                    window: size,
                    stride,
                    node_limit,
                    threads,
                    order,
                    heuristic,
                    time_limit: remaining,
                    window_time_limit,
                    window_memory_limit,
                    is_known_barren: if known_any || per_start { Some(Arc::clone(&known_barren)) } else { None },
                    merge_identical_items: merge_identical,
                    skip_reversals,
                    symbols: only_symbols.map(str::to_string),
                    block: atomic.clone(),
                    progress: progress.clone(),
                    improved: Some(Arc::clone(&improved)),
                    window_done: Some(Arc::clone(&window_done)),
                    ..WindowOptions::default()
                },
            )?;

            moves = result.moves.clone();
            if record_windows {
                record_round(corpus, &run, &result, size, stride, size_from, sw.elapsed() - size_start)?;
            }

            total_nodes += result.nodes_explored;
            total_searched += result.windows_searched;
            total_improved += result.windows_improved;
            total_passes += result.passes;
            if result.timed_out {
                timed_out = true;
                break;
            }

            if grow == 0 {
                break;
            }

            let limited_at_size = run.limited_at_size.load(Ordering::SeqCst);
            if per_start {
                // Only when every window of this size was skipped for its start: the
                // ones that hit a limit now are skipped from the next size on.
                let listed = GrowPolicy::window_count(size_from, size, stride);
                if run.policy.blocked_at_size() as i64 >= listed as i64 {
                    stop_reason = format!(
                        "every start is blocked at size {size} ({} start(s) hit a per-window limit)",
                        run.policy.blocked()
                    );
                    break;
                }

                if limited_at_size && !quiet {
                    outln!("  {} start(s) blocked so far; size {} skips them", run.policy.blocked(), size + grow);
                }
            } else if limited_at_size {
                let book = run.book.lock().unwrap();
                let limited = &book.limited_windows;
                stop_reason = format!(
                    "every window of size {size} was searched, {} of them hit a per-window limit, so size {} was not started: {}{}",
                    limited.len(),
                    size + grow,
                    limited.iter().take(10).cloned().collect::<Vec<_>>().join("; "),
                    if limited.len() > 10 { format!("; and {} more", limited.len() - 10) } else { String::new() }
                );
                break;
            }

            let cap = max_window.min(moves.chars().count() as i32);
            if size + grow > cap {
                stop_reason = format!("next window would exceed {cap}");
                break;
            }

            run.size.store(size + grow, Ordering::SeqCst);
        }
    }

    let elapsed = sw.elapsed();
    {
        let mut book = run.book.lock().unwrap();
        book.log_writer = None;
        book.state_writer = None;
    }

    // Never trust a spliced solution on the optimiser's word - replay it.
    let check = SolutionValidator::validate(&mut Room::new(Arc::clone(&level))?, &moves);
    if !check.solved {
        errln!("BUG: the improved solution does not solve the level ({})", check.error.as_deref().unwrap_or(""));
        return Ok(3);
    }

    let final_length = moves.chars().count() as i32;
    let saved = original - final_length;
    // The window optimiser's results go to window-results.csv only; ff1-results.csv
    // holds plain A* runs (solver/docs/042).

    let size = run.size.load(Ordering::SeqCst);
    outln!();
    outln!("{original} -> {final_length} moves ({saved} saved) - verified");
    outln!(
        "{}{} window(s) searched, {total_improved} improved, {} nodes in {} s{}{}",
        if deep { String::new() } else { format!("{total_passes} pass(es), ") },
        n0(total_searched as i64),
        n0(total_nodes),
        fixed(elapsed.as_secs_f64(), 1),
        match timed_out {
            true if idle > 0 && (seconds <= 0 || elapsed.as_secs_f64() < seconds as f64) => {
                format!(" - nothing more in {idle} s")
            }
            true => " - time limit reached".to_string(),
            false => String::new(),
        },
        if deep || grow == 0 {
            String::new()
        } else {
            format!(
                "; last window {size}{}",
                if stop_reason.is_empty() { String::new() } else { format!(" ({stop_reason})") }
            )
        }
    );

    if saved > 0 {
        outln!();
        outln!("{moves}");
    }

    if let Some(path) = &out_path {
        std::fs::write(path, solution_file_text(&moves))?;
        outln!("written to {path}");
    }

    Ok(0)
}

/// One row of window-results.csv per size (C#'s local `RecordRound`): what
/// this round found, and the longest stretch it proved free of shortcuts. A
/// resumed round counts the windows its state file already knew, and adds to
/// the time already spent.
fn record_round(
    corpus: &Corpus,
    run: &Run,
    result: &OptimizeResult,
    size: i32,
    stride: i32,
    from: i32,
    spent: Duration,
) -> std::io::Result<()> {
    let book = run.book.lock().unwrap();
    let outcomes = &book.outcomes;
    let last = (from - size).max(0);
    let expected = if from < 2 { 0 } else { last / stride + 1 + i32::from(last % stride != 0) };
    let count = |pred: &dyn Fn(&str) -> bool| outcomes.values().filter(|o| pred(o)).count() as i32;
    let ruled_out = count(&|o| o == "none");
    let shortcuts = count(&|o| o == "shortcut");
    let limited = count(&|o| matches!(o, "node-limit" | "memory-limit" | "window-time" | "blocked"));
    let stopped = count(&|o| o == "stopped");
    let listed = outcomes.len() as i32;
    let not_searched = stopped + if result.timed_out { (expected - listed).max(0) } else { 0 };
    let covered = if not_searched == 0 && limited == 0 { Some((size - stride + 1).min(from)) } else { None };

    let mut nodes = result.nodes_explored;
    let mut secs = spent.as_secs_f64();
    if book.known_at_size > 0
        && let Some(before) = WindowResults::load(corpus.docs_dir())?
            .into_iter()
            .find(|r| r.key() == (run.name.as_str(), size, stride, run.heuristic_text.as_str()))
    {
        nodes += before.nodes;
        secs += before.seconds;
    }

    let warning = WindowResults::record(
        corpus,
        [WindowRound::new(
            run.name.as_str(),
            size,
            stride,
            run.heuristic_text.as_str(),
            from,
            result.moves.chars().count() as i32,
            expected.max(listed),
            ruled_out,
            shortcuts,
            Some(limited),
            not_searched,
            covered,
            if run.node_limit == i64::MAX { None } else { Some(run.node_limit) },
            if run.window_seconds > 0 { Some(run.window_seconds) } else { None },
            if run.window_bytes == i64::MAX { None } else { Some(run.window_gb) },
            nodes,
            cs_round(secs, 1),
            if result.timed_out { "run time limit" } else { "" },
            crate::results_file::today_utc(),
        )],
    )?;
    if let Some(warning) = warning {
        errln!("warning: {warning}");
    }

    Ok(())
}
