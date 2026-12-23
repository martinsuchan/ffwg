//! `improve --own-length` (solver/docs/058, no C# counterpart): every start
//! finds the length of its window by itself, as far as a budget of expansions
//! reaches. The uniform rounds of [`WindowOptimizer::optimize`] grow one size for
//! the whole solution, so a cheap stretch gets no longer windows than the
//! dearest one: redhat's 63-move shortcut was never reached.
//!
//! A pass takes starts a quarter of the usual length apart. Each climbs from the
//! usual length: a quarter longer after a window that holds nothing, shorter
//! after one that hits the budget. The shortcuts that save most together are
//! spliced in, and the pass is repeated until it finds none. Then the budget grows.
//! What a window inside a ruled out one could hold is known, so it is not searched
//! again; a window that hit the budget is searched again only with a bigger one.
//!
//! The result does not depend on the number of threads.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::search::WindowSearch;
use super::shared::{Replayer, Shared, Trajectory};
use super::{OptimizeResult, WindowError, WindowOptimizer, WindowOptions, WindowOutcome, WindowReport, n0};

/// Expansions a window gets in the first passes.
const FIRST_BUDGET: i64 = 20_000;
/// Length of the first windows, and the least a start falls back to.
const FIRST_LENGTH: usize = 16;
const SHORTEST: usize = 4;
/// Windows one start searches in a pass, at most.
const TRIES: i32 = 8;

/// A window searched in an earlier run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownLength {
    /// [`WindowReport::id`].
    pub id: String,
    /// `None`: ruled out. Else the expansions it was given without an answer;
    /// `i64::MAX` if more of them would not help (another limit stopped it).
    pub spent: Option<i64>,
}

#[derive(Default)]
struct Known {
    /// First room -> the last room and the length of windows ruled out.
    ruled_out: HashMap<String, Vec<(String, usize)>>,
    /// Id -> the most expansions it was given.
    spent: HashMap<String, i64>,
}

impl Known {
    fn rule_out(&mut self, from: &str, to: &str, length: usize) {
        let list = self.ruled_out.entry(from.to_string()).or_default();
        if !list.iter().any(|(t, l)| *l == length && t == to) {
            list.push((to.to_string(), length));
        }
    }

    fn spend(&mut self, id: String, nodes: i64) {
        let most = self.spent.entry(id).or_default();
        *most = (*most).max(nodes);
    }

    /// The mean over the rooms of the longest ruled out window from there, if there are any.
    fn usual(&self, path: &Trajectory) -> Option<usize> {
        let longest = |i: usize| {
            let from_here = self.ruled_out.get(&path.keys[i])?;
            let on_path = from_here.iter().filter(|(to, length)| path.keys.get(i + length) == Some(to));
            on_path.map(|(_, length)| *length).max()
        };
        let lengths: Vec<usize> = (0..path.keys.len()).filter_map(longest).collect();
        let mean = usize::checked_div(lengths.iter().sum(), lengths.len())?;
        Some(mean.max(SHORTEST))
    }

    /// The budget to begin with: the largest one an earlier run used up on this path,
    /// since it goes on to a larger one only when the smaller finds nothing more.
    fn budget(&self, path: &Trajectory, most: i64) -> i64 {
        let rooms: HashSet<&str> = path.keys.iter().map(String::as_str).collect();
        let on_path = self.spent.iter().filter(|(id, _)| id.split('|').next().is_some_and(|from| rooms.contains(from)));
        let spent: HashSet<i64> = on_path.map(|(_, &nodes)| nodes).collect();
        let mut budget = FIRST_BUDGET.min(most).max(1);
        let mut begin = budget;
        while budget < most {
            budget = larger(budget, most);
            if spent.contains(&budget) {
                begin = budget;
            }
        }
        begin
    }

    /// For each start, the furthest end of a ruled out window that begins there or before.
    fn reach(&self, path: &Trajectory) -> Vec<usize> {
        let mut far = 0;
        (0..path.keys.len())
            .map(|i| {
                for (to, length) in self.ruled_out.get(&path.keys[i]).into_iter().flatten() {
                    if path.keys.get(i + length) == Some(to) {
                        far = far.max(i + length);
                    }
                }
                far
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
struct Gain {
    from: usize,
    to: usize,
    moves: String,
}

impl Gain {
    fn saved(&self) -> usize {
        self.to - self.from - self.moves.len()
    }
}

/// What one start did in a pass.
#[derive(Default)]
struct Climb {
    ruled_out: Option<usize>,
    spent: Vec<(usize, i64)>,
    gain: Option<Gain>,
    nodes: i64,
    windows: i32,
    stopped: bool,
}

fn larger(budget: i64, most: i64) -> i64 {
    budget.checked_mul(5).map_or(most, |five| (five / 2).min(most))
}

fn id_of(path: &Trajectory, from: usize, to: usize) -> String {
    format!("{}|{}|{}", path.keys[from], path.keys[to], to - from)
}

/// The gains without overlaps that save most, from left to right.
fn best_together(gains: &[Gain], length: usize) -> Vec<Gain> {
    let mut order: Vec<&Gain> = gains.iter().collect();
    order.sort_by_key(|g| (g.to, g.from));
    // Per end: the most saved up to there, and the gain that ends there.
    let mut best: Vec<(usize, Option<&Gain>)> = vec![(0, None); length + 1];
    let mut next = 0;
    for i in 1..=length {
        best[i] = (best[i - 1].0, None);
        while next < order.len() && order[next].to == i {
            let saved = best[order[next].from].0 + order[next].saved();
            if saved > best[i].0 {
                best[i] = (saved, Some(order[next]));
            }
            next += 1;
        }
    }

    let mut chosen = Vec::new();
    let mut i = length;
    while i > 0 {
        match best[i].1 {
            Some(g) => {
                chosen.push(g.clone());
                i = g.from;
            }
            None => i -= 1,
        }
    }

    chosen.reverse();
    chosen
}

fn splice(moves: &str, gains: &[Gain]) -> String {
    let mut out = String::with_capacity(moves.len());
    let mut at = 0;
    for g in gains {
        out.push_str(&moves[at..g.from]);
        out.push_str(&g.moves);
        at = g.to;
    }
    out.push_str(&moves[at..]);
    out
}

impl WindowOptimizer {
    /// Shortens `moves` with windows of their own length (see the module docs).
    /// From `options` it takes the threads, the bound, the per-window limits, the time
    /// limits and the callbacks; [`WindowOptions::node_limit`] is the largest budget. `earlier`: windows
    /// known from another run.
    pub fn optimize_own_length(
        &self,
        moves: &str,
        options: &WindowOptions,
        earlier: impl IntoIterator<Item = KnownLength>,
    ) -> Result<OptimizeResult, WindowError> {
        super::at_least("options.Threads", options.threads, 1)?;
        if options.block.is_some() || options.symbols.is_some() || options.windows.is_some() {
            return Err(WindowError::Argument(
                "windows of their own length take no block, symbols or windows (Parameter 'options')".into(),
            ));
        }

        let stopwatch = Instant::now();
        let shared = Arc::new(Shared::new(&self.level, self.reduction_or_verified(moves)?, options)?);
        let mut replay = Replayer::new(&shared)?;
        let mut path = replay.run(&shared, moves).ok_or_else(|| self.not_valid())?;
        let mut moves = moves.to_string();
        let original = moves.len() as i32;
        let searches: Mutex<Vec<WindowSearch>> = Mutex::default();
        // When the last gain came, in milliseconds from the start.
        let last_gain = AtomicU64::new(0);
        let gained = || last_gain.store(stopwatch.elapsed().as_millis() as u64, Ordering::SeqCst);
        let late = || {
            let now = stopwatch.elapsed();
            let last = Duration::from_millis(last_gain.load(Ordering::SeqCst));
            options.time_limit.is_some_and(|limit| now > limit)
                || options.idle_limit.is_some_and(|limit| now.saturating_sub(last) > limit)
        };

        let mut known = Known::default();
        for k in earlier {
            let parts: Vec<&str> = k.id.split('|').collect();
            let [from, to, length] = parts[..] else { continue };
            let Ok(length) = length.parse() else { continue };
            match k.spent {
                None => known.rule_out(from, to, length),
                Some(nodes) => known.spend(k.id.clone(), nodes),
            }
        }

        let mut result = OptimizeResult {
            moves: String::new(),
            original_length: original,
            passes: 0,
            nodes_explored: 0,
            windows_improved: 0,
            windows_searched: 0,
            timed_out: false,
        };
        let mut budget = known.budget(&path, options.node_limit);
        // The mean length ruled out in the last pass, or in an earlier run: where the next one begins.
        let mut usual = known.usual(&path).unwrap_or(FIRST_LENGTH);
        while moves.len() >= 2 {
            let n = moves.len();
            let reach = known.reach(&path);
            if reach[0] == n {
                break; // the whole solution is one ruled out window
            }

            result.passes += 1;
            let pass = result.passes;
            let starts: Vec<usize> = (0..n - 1).step_by((usual / 4).max(1)).collect();
            let climbs: Vec<Mutex<Climb>> = starts.iter().map(|_| Mutex::default()).collect();
            let next = AtomicUsize::new(0);
            // The gains so far, and the length last reported: a run killed in a
            // long pass keeps what it found.
            let so_far: Mutex<(Vec<Gain>, usize)> = Mutex::new((Vec::new(), n));
            let report = |gain: &Gain| {
                let mut so_far = so_far.lock().unwrap();
                so_far.0.push(gain.clone());
                let candidate = splice(&moves, &best_together(&so_far.0, n));
                if candidate.len() < so_far.1
                    && let Ok(mut replay) = Replayer::new(&shared)
                    && replay.run(&shared, &candidate).is_some_and(|r| r.ends_like(&path))
                {
                    so_far.1 = candidate.len();
                    gained();
                    if let Some(improved) = &options.improved {
                        improved(&candidate);
                    }
                }
            };

            let climb = |search: &mut WindowSearch, from: usize| -> Climb {
                let mut out = Climb::default();
                let mut length = usual;
                let mut too_long = usize::MAX;
                let mut tries = 0;
                while tries < TRIES {
                    let to = from.saturating_add(length).min(n);
                    let known_to = reach[from].max(out.ruled_out.unwrap_or(0));
                    if to <= known_to {
                        let covered = known_to - from;
                        if known_to == n || covered + 1 >= too_long {
                            break;
                        }

                        // Well beyond what is known.
                        length = (covered + covered.div_ceil(4).max(2)).min(too_long - 1);
                        continue;
                    }

                    if to - from < 2 {
                        break;
                    }

                    tries += 1;
                    let id = id_of(&path, from, to);
                    let outcome = if known.spent.get(&id).is_some_and(|&most| most >= budget) {
                        WindowOutcome::NodeLimit
                    } else {
                        let began = Instant::now();
                        let (shortcut, nodes, stopped) = search.search(
                            &path.states[from],
                            &path.states[to],
                            (to - from) as i32 - 1,
                            budget,
                            Some(&late),
                        );
                        out.nodes += nodes;
                        if let Some(done) = &options.window_done {
                            done(&WindowReport {
                                pass,
                                start: from as i32,
                                end: to as i32,
                                outcome: search.last_outcome,
                                bound: search.last_bound,
                                nodes,
                                stored: search.last_stored,
                                seconds: began.elapsed().as_secs_f64(),
                                id,
                            });
                        }

                        if stopped {
                            out.stopped = true;
                            break;
                        }

                        out.windows += 1;
                        if let Some(moves) = shortcut {
                            out.gain = Some(Gain { from, to, moves });
                            break;
                        }

                        match search.last_outcome {
                            WindowOutcome::NoShortcut => {}
                            WindowOutcome::NodeLimit => out.spent.push((to, budget)),
                            _ => out.spent.push((to, i64::MAX)),
                        }

                        search.last_outcome
                    };

                    if outcome == WindowOutcome::NoShortcut {
                        out.ruled_out = Some(to);
                        if to == n {
                            break;
                        }

                        length = ((to - from) + (to - from).div_ceil(4)).min(too_long - 1);
                    } else {
                        too_long = to - from;
                        if out.ruled_out.is_some() || too_long <= SHORTEST {
                            break;
                        }

                        length = too_long * 5 / 8;
                    }
                }

                out
            };

            let work = || {
                let kept = searches.lock().unwrap().pop();
                let mut search = kept.unwrap_or_else(|| WindowSearch::new(&shared));
                loop {
                    let k = next.fetch_add(1, Ordering::SeqCst);
                    if k >= starts.len() {
                        break;
                    }

                    let out = if late() {
                        Climb { stopped: true, ..Climb::default() }
                    } else {
                        climb(&mut search, starts[k])
                    };
                    if let Some(gain) = &out.gain {
                        report(gain);
                    }
                    *climbs[k].lock().unwrap() = out;
                }
                searches.lock().unwrap().push(search);
            };

            let workers = (options.threads as usize).min(starts.len());
            if workers <= 1 {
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

            let (mut gains, mut sum, mut count, mut searched) = (Vec::new(), 0, 0, 0);
            for (&from, climb) in starts.iter().zip(climbs) {
                let c = climb.into_inner().unwrap();
                result.nodes_explored += c.nodes;
                searched += c.windows;
                result.timed_out |= c.stopped;
                if let Some(to) = c.ruled_out {
                    known.rule_out(&path.keys[from], &path.keys[to], to - from);
                    sum += to - from;
                    count += 1;
                }
                for (to, nodes) in c.spent {
                    known.spend(id_of(&path, from, to), nodes);
                }
                gains.extend(c.gain);
            }
            result.windows_searched += searched;
            if let Some(mean) = usize::checked_div(sum, count) {
                usual = mean.max(SHORTEST);
            }

            // All that fit together, or else at least the best one that replays.
            let found = !gains.is_empty();
            let mut plans = vec![best_together(&gains, n)];
            gains.sort_by_key(|g| std::cmp::Reverse(g.saved()));
            plans.extend(gains.into_iter().map(|g| vec![g]));
            let taken = plans.into_iter().filter(|_| found).find_map(|plan| {
                let candidate = splice(&moves, &plan);
                let replayed = replay.run(&shared, &candidate).filter(|r| r.ends_like(&path))?;
                Some((plan, candidate, replayed))
            });
            let mut spliced = 0;
            if let Some((plan, candidate, replayed)) = taken {
                for g in &plan {
                    if let Some(progress) = &options.progress {
                        progress(&format!("  [{}..{}] {} -> {} moves", g.from, g.to, g.to - g.from, g.moves.len()));
                    }
                }
                spliced = plan.len() as i32;
                moves = candidate;
                path = replayed;
                if moves.len() < so_far.lock().unwrap().1 {
                    gained();
                }
                if let Some(improved) = &options.improved {
                    improved(&moves);
                }
            }
            result.windows_improved += spliced;
            if let Some(progress) = &options.progress {
                progress(&format!(
                    "  pass {pass}, {} nodes per window: {} windows from {} starts, {spliced} spliced, {} moves, usual length {usual}, {:.1} s",
                    n0(budget),
                    n0(searched as i64),
                    n0(starts.len() as i64),
                    moves.len(),
                    stopwatch.elapsed().as_secs_f64()
                ));
            }

            if result.timed_out {
                break;
            }

            if spliced == 0 {
                if budget >= options.node_limit {
                    break;
                }

                budget = larger(budget, options.node_limit);
            }
        }

        result.moves = moves;
        Ok(result)
    }
}
