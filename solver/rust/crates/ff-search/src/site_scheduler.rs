//! Port of `SiteScheduler.cs`: the decisions of `improve --deep` (solver/docs/032,
//! "per-site scheduling"), without threads or search, so they can be tested on
//! their own. Each group of sites climbs independently: its window is its span
//! padded by its own pad; a window that holds no shortcut makes the next one (one
//! `pad_step` wider per side) available at once, a window that hits a per-window
//! limit ends the group. The workers never wait for each other to finish a round:
//! whoever is free takes the shortest available window, so cheap windows climb
//! fast while a big one runs.
//!
//! **Rules**, applied by [`SiteScheduler::try_next`] until nothing changes:
//!
//! - An idle group whose window is longer than `max_window` is *too long*, one
//!   whose window is (or contains) a blocked one is *blocked*; both are final and
//!   take no part in merging (a neighbour may overlap their windows).
//! - An idle group whose window was already searched climbs at once; a searched
//!   window that is the whole solution leaves nothing to grow: *done*.
//! - Idle groups whose windows overlap merge: the union of their spans, at the
//!   smaller of their pads. Windows that only touch stay apart, since their
//!   shortcuts splice independently.
//! - A job is started only if its window overlaps no running job's window, so
//!   windows in flight never overlap: a splice of one leaves the others' rooms
//!   intact. A group overlapping a running window waits until that job ends.
//! - Of the startable groups, the shortest window goes first (then the leftmost).
//!
//! Indices are the current solution's. After a splice the caller reports it
//! ([`SiteScheduler::splice`], which shifts the running windows past it) and
//! rebuilds the groups from the new sites ([`SiteScheduler::rebuild`]): every
//! idle group starts again at the start pad, and the windows it already
//! searched are passed at once.
//!
//! Indices stay `i32` as in C#: windows are computed as `span - pad` and clamped.

use std::fmt::Write as _;

/// One window handed out by [`SiteScheduler`]: `[start, end]` in the current
/// trajectory's indices, around the group of sites `[span_start, span_end]`
/// padded by `pad` on each side (clamped to the solution). `sites` counts the
/// sites in the group; `first_site..=last_site` are their numbers (1-based, by
/// position at the last rebuild), for the console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteJob {
    pub id: i32,
    pub start: i32,
    pub end: i32,
    pub span_start: i32,
    pub span_end: i32,
    pub pad: i32,
    pub sites: i32,
    pub first_site: i32,
    pub last_site: i32,
}

impl SiteJob {
    pub fn length(&self) -> i32 {
        self.end - self.start
    }

    /// `site 3` or `sites 2-4`.
    pub fn label(&self) -> String {
        if self.first_site == self.last_site {
            format!("site {}", self.first_site)
        } else {
            format!("sites {}-{}", self.first_site, self.last_site)
        }
    }
}

/// What the caller knows about a window, by its rooms: see [`SiteScheduler::try_next`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteWindowStatus {
    /// Not searched yet.
    New,
    /// Searched before (this run or `--state`) and holds no shortcut: the group climbs past it at once.
    Searched,
    /// It is, or contains, a window that hit a per-window limit: the group grows no further.
    Blocked,
}

/// How a job handed out by [`SiteScheduler::try_next`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteOutcome {
    /// Searched, no shortcut: the group's next window (one pad step wider) becomes available.
    NoShortcut,
    /// Hit a per-window limit: the group is blocked and grows no further.
    Limit,
    /// Found a shortcut that was spliced in: the group goes; the caller splices and rebuilds.
    Shortcut,
    /// Stopped by the run's time limit, or discarded: the group stays at this window.
    Stopped,
}

/// What [`SiteScheduler::try_next`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteNext {
    /// A job to run.
    Job,
    /// Nothing to start now, but a running job may make something available.
    Wait,
    /// Nothing running and nothing to start: the climb is over.
    Done,
}

/// The counts [`SiteScheduler::describe`] prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SiteCounts {
    pub running: i32,
    pub waiting: i32,
    pub blocked: i32,
    pub too_long: i32,
    pub done: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupState {
    Idle,
    Running,
    Blocked,
    TooLong,
    Done,
}

#[derive(Clone, Debug)]
struct Group {
    span_start: i32,
    span_end: i32,
    pad: i32,
    sites: i32,
    first_site: i32,
    last_site: i32,
    state: GroupState,
    job: Option<SiteJob>,
}

/// See the module docs.
#[derive(Debug)]
pub struct SiteScheduler {
    start_pad: i32,
    pad_step: i32,
    max_window: i32,
    groups: Vec<Group>,
    jobs: i32,
    length: i32,
}

impl SiteScheduler {
    /// `start_pad`: the pad every group starts at (and starts again at after a
    /// splice); must not be negative. `pad_step`: moves added on each side when a
    /// group climbs; at least 1. `max_window`: longest window started; 0 or less
    /// (or `i32::MAX`) for no limit.
    pub fn new(start_pad: i32, pad_step: i32, max_window: i32) -> SiteScheduler {
        assert!(start_pad >= 0, "startPad ('{start_pad}') must be a non-negative value.");
        SiteScheduler {
            start_pad,
            pad_step: pad_step.max(1),
            max_window: if max_window > 0 { max_window } else { i32::MAX },
            groups: Vec::new(),
            jobs: 0,
            length: 0,
        }
    }

    /// The current solution's length in moves.
    pub fn length(&self) -> i32 {
        self.length
    }

    /// The jobs running now, in their current indices.
    pub fn running(&self) -> Vec<SiteJob> {
        self.groups.iter().filter(|g| g.state == GroupState::Running).map(|g| g.job.clone().unwrap()).collect()
    }

    /// The running job with this id, in its current indices, or `None`.
    pub fn current(&self, id: i32) -> Option<SiteJob> {
        self.groups.iter().find(|g| g.job.as_ref().is_some_and(|j| j.id == id)).and_then(|g| g.job.clone())
    }

    /// The groups afresh from `sites` (spans of the current solution, any
    /// order). The running jobs stay; a site inside a running window belongs to
    /// that job's group. Every other site gets its own group at the start pad;
    /// they merge in [`SiteScheduler::try_next`]. Blocked, too-long and done
    /// groups are forgotten: the caller's window knowledge blocks them again if
    /// they still are.
    pub fn rebuild(&mut self, length: i32, sites: &[(i32, i32)]) {
        assert!(length >= 0, "length ('{length}') must be a non-negative value.");
        self.length = length;
        let mut groups: Vec<Group> = Vec::new();
        for g in self.groups.drain(..) {
            if g.state == GroupState::Running {
                groups.push(Group { sites: 0, ..g });
            }
        }

        let running = groups.len();
        let mut sorted: Vec<(i32, i32)> =
            sites.iter().map(|&(s, e)| (s.min(e).clamp(0, length), s.max(e).clamp(0, length))).collect();
        // C# OrderBy(Start).ThenBy(End): stable, and ties are equal pairs anyway.
        sorted.sort();
        for (k, &(start, end)) in sorted.iter().enumerate() {
            let number = k as i32 + 1;
            let owner = groups[..running].iter_mut().find(|r| {
                let job = r.job.as_ref().unwrap();
                job.start <= start && end <= job.end
            });
            if let Some(owner) = owner {
                if owner.sites == 0 {
                    owner.first_site = number;
                }

                owner.last_site = number;
                owner.sites += 1;
                continue;
            }

            groups.push(Group {
                span_start: start,
                span_end: end,
                pad: self.start_pad,
                sites: 1,
                first_site: number,
                last_site: number,
                state: GroupState::Idle,
                job: None,
            });
        }

        for r in groups[..running].iter_mut() {
            if r.sites == 0 {
                r.sites = r.job.as_ref().unwrap().sites; // its sites moved or went: keep the job's own count
            }
        }

        self.groups = groups;
    }

    /// Moves `[start, end)` were replaced by `replacement` moves. Running windows
    /// after it shift by the change; one overlapping it is a bug (the scheduler
    /// never runs overlapping windows, and only a finished job splices): C#
    /// throws `InvalidOperationException`, this returns `Err` with its message.
    /// Call [`SiteScheduler::rebuild`] next.
    pub fn splice(&mut self, start: i32, end: i32, replacement: i32) -> Result<(), String> {
        let delta = replacement - (end - start);
        self.length += delta;
        for g in self.groups.iter_mut().filter(|g| g.state == GroupState::Running) {
            let job = g.job.as_mut().unwrap();
            if job.start >= end {
                job.start += delta;
                job.end += delta;
                job.span_start += delta;
                job.span_end += delta;
                g.span_start += delta;
                g.span_end += delta;
            } else if job.end > start {
                return Err(format!(
                    "running window [{}..{}] overlaps the splice [{start}..{end}]",
                    job.start, job.end
                ));
            }
        }

        Ok(())
    }

    /// Settles the groups (climb past searched windows, block, merge; see the
    /// module docs) and starts the shortest startable window, if any. `status`
    /// says what is known about the window `[start, end]` of the current
    /// solution. Returns the job started with [`SiteNext::Job`].
    pub fn try_next(&mut self, status: &mut dyn FnMut(i32, i32) -> SiteWindowStatus) -> (SiteNext, Option<SiteJob>) {
        self.settle(status);

        let running: Vec<(i32, i32)> = self
            .groups
            .iter()
            .filter(|g| g.state == GroupState::Running)
            .map(|g| {
                let job = g.job.as_ref().unwrap();
                (job.start, job.end)
            })
            .collect();
        let mut best: Option<usize> = None;
        let mut best_window = (0, 0);
        for (index, g) in self.groups.iter().enumerate() {
            if g.state != GroupState::Idle {
                continue;
            }

            let (s, e) = self.window(g);
            if running.iter().any(|&(rs, re)| s < re && rs < e) {
                continue;
            }

            if best.is_none()
                || e - s < best_window.1 - best_window.0
                || (e - s == best_window.1 - best_window.0 && s < best_window.0)
            {
                best = Some(index);
                best_window = (s, e);
            }
        }

        if let Some(index) = best {
            self.jobs += 1;
            let g = &mut self.groups[index];
            let job = SiteJob {
                id: self.jobs,
                start: best_window.0,
                end: best_window.1,
                span_start: g.span_start,
                span_end: g.span_end,
                pad: g.pad,
                sites: g.sites,
                first_site: g.first_site,
                last_site: g.last_site,
            };
            g.state = GroupState::Running;
            g.job = Some(job.clone());
            return (SiteNext::Job, Some(job));
        }

        (if running.is_empty() { SiteNext::Done } else { SiteNext::Wait }, None)
    }

    /// The job with this id ended so (see [`SiteOutcome`]). An unknown id (a job
    /// a rebuild could not place) is ignored.
    pub fn complete(&mut self, job: &SiteJob, outcome: SiteOutcome) {
        let Some(index) =
            self.groups.iter().position(|x| x.state == GroupState::Running && x.job.as_ref().unwrap().id == job.id)
        else {
            return;
        };

        let length = self.length;
        let pad_step = self.pad_step;
        let g = &mut self.groups[index];
        let current = g.job.take().unwrap();
        match outcome {
            SiteOutcome::NoShortcut => {
                if current.start == 0 && current.end == length {
                    g.state = GroupState::Done;
                } else {
                    g.state = GroupState::Idle;
                    g.pad = current.pad + pad_step;
                }
            }
            SiteOutcome::Limit => g.state = GroupState::Blocked,
            SiteOutcome::Shortcut => {
                self.groups.remove(index);
            }
            SiteOutcome::Stopped => g.state = GroupState::Idle,
        }
    }

    /// The groups as one line: `4 site(s) -> 3 group(s): 1 running, 1 waiting, 1
    /// blocked, 0 too long, 0 done: [81..134] 53 (pad 0, running), ...`. Call it
    /// after [`SiteScheduler::try_next`], which settles them.
    pub fn describe(&self) -> String {
        let sites: i32 = self.groups.iter().map(|g| g.sites).sum();
        let c = self.counts();
        let mut line = format!(
            "{sites} site(s) -> {} group(s): {} running, {} waiting, {} blocked, {} too long, {} done",
            self.groups.len(),
            c.running,
            c.waiting,
            c.blocked,
            c.too_long,
            c.done
        );
        let mut live: Vec<&Group> =
            self.groups.iter().filter(|g| matches!(g.state, GroupState::Running | GroupState::Idle)).collect();
        live.sort_by_key(|g| self.window(g).0); // stable, as LINQ OrderBy
        if !live.is_empty() {
            line.push_str(": ");
            for (n, g) in live.iter().enumerate() {
                if n > 0 {
                    line.push_str(", ");
                }

                let (s, e) = self.window(g);
                let running = if g.state == GroupState::Running { ", running" } else { "" };
                let _ = write!(line, "[{s}..{e}] {} (pad {}{running})", e - s, g.pad);
            }
        }

        line
    }

    /// The counts [`SiteScheduler::describe`] prints: groups running, waiting,
    /// blocked, too long, done.
    pub fn counts(&self) -> SiteCounts {
        let count = |state: GroupState| self.groups.iter().filter(|g| g.state == state).count() as i32;
        SiteCounts {
            running: count(GroupState::Running),
            waiting: count(GroupState::Idle),
            blocked: count(GroupState::Blocked),
            too_long: count(GroupState::TooLong),
            done: count(GroupState::Done),
        }
    }

    fn window(&self, g: &Group) -> (i32, i32) {
        window_of(g, self.length)
    }

    fn settle(&mut self, status: &mut dyn FnMut(i32, i32) -> SiteWindowStatus) {
        // Each change climbs a pad (a window only grows, up to the whole
        // solution), ends a group or merges two, so this stops.
        let length = self.length;
        let mut changed = true;
        while changed {
            changed = false;
            for g in self.groups.iter_mut() {
                if g.state != GroupState::Idle {
                    continue;
                }

                let (s, e) = window_of(g, length);
                if e - s > self.max_window {
                    g.state = GroupState::TooLong;
                    continue;
                }

                // Shorter than 2 moves: nothing to shorten, as if searched.
                let known = if e - s < 2 { SiteWindowStatus::Searched } else { status(s, e) };
                if known == SiteWindowStatus::Blocked {
                    g.state = GroupState::Blocked;
                } else if known == SiteWindowStatus::Searched {
                    if s == 0 && e == length {
                        g.state = GroupState::Done;
                    } else {
                        g.pad += self.pad_step;
                        changed = true;
                    }
                }
            }

            // Overlapping idle windows merge, left to right; the merged window
            // may reach the next one too, which the next sweep of this loop catches.
            let mut idle: Vec<usize> =
                (0..self.groups.len()).filter(|&i| self.groups[i].state == GroupState::Idle).collect();
            // C# OrderBy(Start).ThenBy(End): a stable sort on the pair.
            idle.sort_by_key(|&i| window_of(&self.groups[i], length));
            let mut removed = vec![false; self.groups.len()];
            for k in 1..idle.len() {
                let (cur, next) = (idle[k - 1], idle[k]);
                if window_of(&self.groups[next], length).0 < window_of(&self.groups[cur], length).1 {
                    let c = self.groups[cur].clone();
                    let n = &mut self.groups[next];
                    n.span_start = c.span_start.min(n.span_start);
                    n.span_end = c.span_end.max(n.span_end);
                    n.pad = c.pad.min(n.pad);
                    n.sites += c.sites;
                    n.first_site = c.first_site.min(n.first_site);
                    n.last_site = c.last_site.max(n.last_site);
                    removed[cur] = true;
                    changed = true;
                }
            }

            if removed.iter().any(|&r| r) {
                let mut index = 0;
                self.groups.retain(|_| {
                    let keep = !removed[index];
                    index += 1;
                    keep
                });
            }
        }
    }
}

fn window_of(g: &Group, length: i32) -> (i32, i32) {
    if g.state == GroupState::Running {
        let job = g.job.as_ref().unwrap();
        (job.start, job.end)
    } else {
        (0.max(g.span_start - g.pad), length.min(g.span_end + g.pad))
    }
}
