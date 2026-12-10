//! Port of `WindowOptimizer.Sites.cs`: `improve --deep` (solver/docs/032),
//! windows only around the **sites**, each group of sites climbing on its own
//! ([`SiteScheduler`]). No rounds: a free worker takes the shortest window
//! available, so a cheap site keeps climbing while a big window runs.
//!
//! A shortcut is spliced in as soon as its window ends, after a replay that must
//! end like the current path, then the sites are asked again and the groups
//! rebuilt; [`WindowOptions::improved`] hears of it at once. The windows still
//! running were started on older moves; they never overlap one another, so the
//! splice left each intact, and each is found again by its two rooms when it
//! ends (a job whose rooms are gone is discarded).
//!
//! Threads: C#'s `lock (gate)` + `Monitor.Wait/PulseAll` is a `Mutex` +
//! `Condvar`; a worker that panics stops the others (their searches poll the
//! abort flag) and the panic is resumed once they are all done, as C# rethrows
//! the first exception.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

use ff_physics::RoomSnapshot;

use super::search::WindowSearch;
use super::shared::{Replayer, Shared, Trajectory};
use super::{OptimizeResult, WindowError, WindowOptimizer, WindowOptions, WindowOutcome, WindowReport};
use crate::site_scheduler::{SiteJob, SiteNext, SiteOutcome, SiteScheduler, SiteWindowStatus};

/// C# `Func<string, IReadOnlyList<(int Start, int End)>>`: the sites of a solution.
pub type SitesFn = Arc<dyn Fn(&str) -> Vec<(i32, i32)> + Send + Sync>;
/// C# `Func<int, int, bool>`: whether `[start, end]` contains a blocked window.
pub type BlockedTest = Box<dyn Fn(i32, i32) -> bool + Send + Sync>;
/// C# `Func<IReadOnlyList<string>, Func<int, int, bool>>` (`ContainsBlocked`).
pub type ContainsBlockedFn = Arc<dyn Fn(&[String]) -> BlockedTest + Send + Sync>;
/// C# `Action<SiteJob>` (`Started`).
pub type StartedFn = Arc<dyn Fn(&SiteJob) + Send + Sync>;

/// How [`WindowOptimizer::optimize_sites`] climbs around the sites (C# `SiteClimbOptions`).
#[derive(Clone)]
pub struct SiteClimbOptions {
    /// The sites of a solution: spans `(start, end)` of its trajectory (as a
    /// window's). Asked once at the start and again after every splice.
    pub sites: SitesFn,
    /// The pad every group starts at, and starts again at after a splice. 0: the window is the site itself.
    pub start_pad: i32,
    /// Moves added on each side when a group climbs after a window that held no shortcut; at least 1.
    pub pad_step: i32,
    /// Longest window started; 0 or less (or `i32::MAX`) for no limit.
    pub max_window: i32,
    /// Given the current trajectory's state keys, a test of whether the window
    /// `[start, end]` contains a blocked window (one that hit a per-window
    /// limit, now or in an earlier run): `improve --deep` passes
    /// `DeepRun.ContainsBlocked`. Asked again after every limit, splice and
    /// window `is_known_barren` knew. Without it only a group whose own window
    /// hit a limit stops, until the next splice.
    pub contains_blocked: Option<ContainsBlockedFn>,
    /// Called with each job as it starts, in the solution's indices at that moment.
    pub started: Option<StartedFn>,
    /// Called with the plan after the start and after every splice, and with the reason the climb ended.
    pub log: Option<super::TextFn>,
}

impl SiteClimbOptions {
    /// The C# defaults (`StartPad` 0, `PadStep` 2, `MaxWindow` int.MaxValue) around `sites`.
    pub fn new(sites: SitesFn) -> SiteClimbOptions {
        SiteClimbOptions {
            sites,
            start_pad: 0,
            pad_step: 2,
            max_window: i32::MAX,
            contains_blocked: None,
            started: None,
            log: None,
        }
    }
}

/// Everything C# guards with `lock (gate)`.
struct Gate {
    moves: String,
    path: Trajectory,
    replay: Replayer,
    scheduler: SiteScheduler,
    barren: HashSet<String>,
    /// Ids that hit a limit, for a caller without `contains_blocked`.
    limited: HashSet<String>,
    job_keys: HashMap<i32, (String, String)>,
    /// Rebuilt lazily from `climb.contains_blocked`.
    blocked: Option<BlockedTest>,
    total_nodes: i64,
    searched: i32,
    spliced: i32,
    stopping: bool,
    timed_out: bool,
    plan_pending: bool,
    failed: bool,
}

fn id_of(path: &Trajectory, i: i32, j: i32) -> String {
    format!("{}|{}|{}", path.keys[i as usize], path.keys[j as usize], j - i)
}

fn contains_blocked(
    blocked: &mut Option<BlockedTest>,
    climb: &SiteClimbOptions,
    path: &Trajectory,
    i: i32,
    j: i32,
) -> bool {
    let test = blocked.get_or_insert_with(|| match &climb.contains_blocked {
        Some(f) => f(&path.keys),
        None => Box::new(|_, _| false),
    });
    test(i, j)
}

impl WindowOptimizer {
    /// `improve --deep` (solver/docs/032); see the module docs. From `options`
    /// it takes the per-window limits, `threads`, `heuristic`,
    /// `merge_identical_items`, `skip_reversals`, `is_known_barren`,
    /// `time_limit` and the callbacks ([`WindowReport::pass`] is the job's
    /// number); not the tiling. Window ids are built as in `optimize`, so
    /// `--state` files carry over.
    pub fn optimize_sites(
        &self,
        moves: &str,
        options: &WindowOptions,
        climb: &SiteClimbOptions,
    ) -> Result<OptimizeResult, WindowError> {
        if options.threads < 1 {
            return Err(WindowError::Argument(format!(
                "options.Threads ('{}') must be greater than or equal to '1'. (Parameter 'options.Threads')",
                options.threads
            )));
        }

        if options.block.is_some() {
            return Err(WindowError::Argument(
                "an atomic block is not supported by the site climb (Parameter 'options')".into(),
            ));
        }

        let stopwatch = Instant::now();
        let reduction = self.reduction_or_verified(moves)?;
        let shared = Arc::new(Shared::new(&self.level, reduction, options)?);
        let mut replay = Replayer::new(&shared)?;
        let out_of_time = |now: Instant| options.time_limit.is_some_and(|limit| now.duration_since(stopwatch) > limit);

        // What the searches poll: the time limit, or a worker that failed.
        let abort = AtomicBool::new(false);
        let stop = || abort.load(Ordering::SeqCst) || out_of_time(Instant::now());

        let path = replay.run(&shared, moves).ok_or_else(|| self.not_valid())?;
        let original = moves.len() as i32;
        let gate = Mutex::new(Gate {
            moves: moves.to_string(),
            path,
            replay,
            scheduler: SiteScheduler::new(climb.start_pad, climb.pad_step, climb.max_window),
            barren: HashSet::new(),
            limited: HashSet::new(),
            job_keys: HashMap::new(),
            blocked: None,
            total_nodes: 0,
            searched: 0,
            spliced: 0,
            stopping: false,
            timed_out: false,
            plan_pending: true,
            failed: false,
        });
        let wake = Condvar::new();
        let failure: Mutex<Option<Box<dyn std::any::Any + Send>>> = Mutex::new(None);

        let lock = || -> MutexGuard<'_, Gate> { gate.lock().unwrap_or_else(|e| e.into_inner()) };

        let rebuild = |g: &mut Gate| {
            let sites = if g.moves.len() >= 2 { (climb.sites)(&g.moves) } else { Vec::new() };
            g.scheduler.rebuild(g.moves.len() as i32, &sites);
            g.plan_pending = true;
        };

        // Where the job's window is now: where the scheduler moved it, if its rooms
        // are still there, else wherever those two rooms are the job's length apart.
        let locate = |g: &Gate, job: &SiteJob| -> Option<(i32, i32)> {
            let (start_key, end_key) = &g.job_keys[&job.id];
            let keys = &g.path.keys;
            if let Some(t) = g.scheduler.current(job.id)
                && (t.end as usize) < keys.len()
                && &keys[t.start as usize] == start_key
                && &keys[t.end as usize] == end_key
            {
                return Some((t.start, t.end));
            }

            let length = job.length() as usize;
            let mut i = 0;
            while i + length < keys.len() {
                if &keys[i] == start_key && &keys[i + length] == end_key {
                    return Some((i as i32, (i + length) as i32));
                }

                i += 1;
            }

            None
        };

        // Under the gate: report the window and act on how it ended.
        let finish = |g: &mut Gate,
                      job: &SiteJob,
                      search: &WindowSearch,
                      shortcut: Option<String>,
                      nodes: i64,
                      stopped: bool,
                      seconds: f64| {
            let (start_key, end_key) = g.job_keys[&job.id].clone();
            let id = format!("{start_key}|{end_key}|{}", job.length());
            let at = locate(g, job);
            let (i, j) = at.unwrap_or((job.start, job.end));
            if let Some(done) = &options.window_done {
                done(&WindowReport {
                    pass: job.id,
                    start: i,
                    end: j,
                    outcome: search.last_outcome,
                    bound: search.last_bound,
                    nodes,
                    stored: search.last_stored,
                    seconds,
                    id: id.clone(),
                });
            }

            if stopped {
                g.timed_out |= !g.failed;
                g.stopping = true;
                g.scheduler.complete(job, SiteOutcome::Stopped);
                return;
            }

            g.searched += 1;
            g.total_nodes += nodes;
            if at.is_none() {
                // Its rooms are gone (cannot happen while windows in flight never
                // overlap): drop the result and plan afresh.
                if let Some(progress) = &options.progress {
                    progress(&format!("  [{}..{}] lost its rooms in a splice; result discarded", job.start, job.end));
                }

                g.scheduler.complete(job, SiteOutcome::Shortcut);
                rebuild(g);
                return;
            }

            if matches!(
                search.last_outcome,
                WindowOutcome::NodeLimit | WindowOutcome::MemoryLimit | WindowOutcome::WindowTimeLimit
            ) {
                g.limited.insert(id);
                g.blocked = None; // the caller blocked it in window_done
                g.scheduler.complete(job, SiteOutcome::Limit);
                return;
            }

            if let Some(shortcut) = shortcut {
                let (iu, ju) = (i as usize, j as usize);
                let candidate = format!("{}{}{}", &g.moves[..iu], shortcut, &g.moves[ju..]);
                if let Some(replayed) = g.replay.run(&shared, &candidate)
                    && replayed.ends_like(&g.path)
                {
                    if let Some(progress) = &options.progress {
                        progress(&format!(
                            "  [{i}..{j}] {} -> {} moves ({} total)",
                            j - i,
                            shortcut.len(),
                            candidate.len()
                        ));
                    }

                    g.moves = candidate;
                    g.path = replayed;
                    g.blocked = None;
                    g.spliced += 1;
                    g.scheduler.complete(job, SiteOutcome::Shortcut);
                    g.scheduler.splice(i, j, shortcut.len() as i32).unwrap_or_else(|m| panic!("{m}"));
                    rebuild(g);
                    if let Some(improved) = &options.improved {
                        improved(&g.moves);
                    }

                    return;
                }
            }

            g.barren.insert(id);
            g.scheduler.complete(job, SiteOutcome::NoShortcut);
        };

        let work = || {
            let mut search = WindowSearch::new(&shared);
            loop {
                let job: SiteJob;
                let from: RoomSnapshot;
                let to: RoomSnapshot;
                {
                    let mut guard = lock();
                    loop {
                        if guard.stopping || guard.failed {
                            return;
                        }

                        if options.time_limit.is_some() && out_of_time(Instant::now()) {
                            guard.timed_out = true;
                            guard.stopping = true;
                            wake.notify_all();
                            return;
                        }

                        let g = &mut *guard;
                        let Gate { scheduler, barren, limited, blocked, path, .. } = g;
                        let mut status = |i: i32, j: i32| -> SiteWindowStatus {
                            if contains_blocked(blocked, climb, path, i, j) {
                                return SiteWindowStatus::Blocked;
                            }

                            let id = id_of(path, i, j);
                            if limited.contains(&id) {
                                return SiteWindowStatus::Blocked;
                            }

                            if barren.contains(&id) {
                                return SiteWindowStatus::Searched;
                            }

                            if options.is_known_barren.as_ref().is_none_or(|known| !known(&id)) {
                                return SiteWindowStatus::New;
                            }

                            // Known: barren, or a limit the caller now blocks (DeepRun does, in is_known_barren).
                            *blocked = None;
                            if contains_blocked(blocked, climb, path, i, j) {
                                return SiteWindowStatus::Blocked;
                            }

                            barren.insert(id);
                            SiteWindowStatus::Searched
                        };
                        let (next, started) = scheduler.try_next(&mut status);
                        if g.plan_pending {
                            g.plan_pending = false;
                            if let Some(log) = &climb.log {
                                log(&format!(
                                    "--- plan ({} moves, {:.0} s so far): {}",
                                    g.moves.len(),
                                    stopwatch.elapsed().as_secs_f64(),
                                    g.scheduler.describe()
                                ));
                            }
                        }

                        if next == SiteNext::Job {
                            job = started.unwrap();
                            break;
                        }

                        if next == SiteNext::Done {
                            let c = g.scheduler.counts();
                            if let Some(log) = &climb.log {
                                log(&format!(
                                    "--- nothing left to search ({:.0} s): {} group(s) blocked by a window that hit a limit, {} over the size limit, {} covering the whole solution",
                                    stopwatch.elapsed().as_secs_f64(),
                                    c.blocked,
                                    c.too_long,
                                    c.done
                                ));
                            }

                            g.stopping = true;
                            wake.notify_all();
                            return;
                        }

                        guard = wake.wait(guard).unwrap_or_else(|e| e.into_inner());
                    }

                    let g = &mut *guard;
                    g.job_keys.insert(
                        job.id,
                        (g.path.keys[job.start as usize].clone(), g.path.keys[job.end as usize].clone()),
                    );
                    from = g.path.states[job.start as usize].clone();
                    to = g.path.states[job.end as usize].clone();
                    if let Some(started) = &climb.started {
                        started(&job);
                    }
                }

                let began = Instant::now();
                let (shortcut, nodes, stopped) =
                    search.search(&from, &to, job.length() - 1, options.node_limit, Some(&stop));
                let mut guard = lock();
                finish(&mut guard, &job, &search, shortcut, nodes, stopped, began.elapsed().as_secs_f64());
                guard.job_keys.remove(&job.id);
                wake.notify_all();
                if stopped {
                    return;
                }
            }
        };

        // A worker that fails stops the others (their searches poll the abort) and
        // the panic is resumed once they are all done.
        let guarded = || {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(work)) {
                let mut g = lock();
                let mut first = failure.lock().unwrap_or_else(|e| e.into_inner());
                if first.is_none() {
                    *first = Some(payload);
                }

                g.failed = true;
                g.stopping = true;
                abort.store(true, Ordering::SeqCst);
                wake.notify_all();
            }
        };

        rebuild(&mut lock());
        let workers = options.threads.max(1) as usize;
        if workers == 1 {
            guarded();
        } else {
            std::thread::scope(|scope| {
                for t in 0..workers {
                    std::thread::Builder::new()
                        .name(format!("site worker {t}"))
                        .spawn_scoped(scope, guarded)
                        .expect("spawn a site worker");
                }
            });
        }

        if let Some(payload) = failure.into_inner().unwrap_or_else(|e| e.into_inner()) {
            resume_unwind(payload);
        }

        let g = gate.into_inner().unwrap_or_else(|e| e.into_inner());
        Ok(OptimizeResult {
            original_length: original,
            passes: g.spliced + 1,
            nodes_explored: g.total_nodes,
            windows_improved: g.spliced,
            windows_searched: g.searched,
            timed_out: g.timed_out,
            moves: g.moves,
        })
    }
}
