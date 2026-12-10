//! Port of `Micro/MicroFuzzer.cs` (`FuzzRoom`, `MicroFuzzer`): differential
//! fuzzing - random small rooms, every check of `micro_checks` against the
//! oracle, and every violation either attributed to an open finding or
//! reported as new. `generate` draws exactly the C# rooms for a (seed, index).
//!
//! The matrix part runs the in-scope variants only (no macro / items /
//! layouts columns).

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ff_physics::{Level, LevelJson, Room};
use ff_testkit::{MicroLevel, XorShift};

use super::micro_checks::{self, Violation};
use super::reference_bfs::{self, StateGraph};
use super::variants;

/// One placed model of a [`FuzzRoom`] (C# `FuzzRoom.Placed`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub key: char,
    pub kind: String,
    pub cells: Vec<(i32, i32)>,
    pub is_left: bool,
    pub goal: String,
}

/// A random room in editable form: a wall grid plus placed models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzRoom {
    /// `[y][x]`.
    pub walls: Vec<Vec<bool>>,
    pub models: Vec<Placed>,
}

impl FuzzRoom {
    pub fn width(&self) -> usize {
        self.walls[0].len()
    }

    pub fn height(&self) -> usize {
        self.walls.len()
    }

    /// The same room as a .lvl file, so a fuzz finding can be pasted straight into Levels/.
    pub fn to_lvl(&self, header: Option<&str>) -> String {
        let mut grid: Vec<Vec<char>> =
            self.walls.iter().map(|row| row.iter().map(|&w| if w { 'X' } else { '.' }).collect()).collect();
        for m in &self.models {
            for &(x, y) in &m.cells {
                grid[y as usize][x as usize] = m.key;
            }
        }

        let mut text = String::from(header.unwrap_or(""));
        for m in &self.models {
            let facing = if m.is_left { "" } else { " >" };
            let goal = if m.goal == default_goal(&m.kind) { String::new() } else { format!(" {}", m.goal) };
            text.push_str(&format!("# {}: {}{facing}{goal}\n", m.key, m.kind));
        }

        for row in &grid {
            text.extend(row.iter());
            text.push('\n');
        }

        text
    }

    pub fn to_json(&self, name: &str) -> ff_physics::Result<LevelJson> {
        Ok(MicroLevel::parse(name, &self.to_lvl(Some("# expect: none\n")))?.json)
    }
}

fn default_goal(kind: &str) -> &'static str {
    if kind.starts_with("fish_") { "goal_escape" } else { "goal_no" }
}

/// C# `MicroFuzzer.Finding`.
#[derive(Clone, Debug)]
pub struct Finding {
    pub check: String,
    pub cause: Option<String>,
    pub message: String,
}

/// C# `MicroFuzzer.Case`.
#[derive(Clone, Debug)]
pub struct Case {
    pub index: i32,
    pub room: FuzzRoom,
    pub optimum: Option<i32>,
    pub states: usize,
    pub findings: Vec<Finding>,
}

const ITEM_SHAPES: [&[(i32, i32)]; 5] =
    [&[(0, 0)], &[(0, 0), (1, 0)], &[(0, 0), (0, 1)], &[(0, 0), (1, 0), (0, 1), (1, 1)], &[(0, 0), (1, 0), (2, 0)]];

const SMALL_FISH: &[(i32, i32)] = &[(0, 0), (1, 0), (2, 0)];

const BIG_FISH: &[(i32, i32)] = &[(0, 0), (1, 0), (2, 0), (3, 0), (0, 1), (1, 1), (2, 1), (3, 1)];

/// C# `MicroFuzzer.Generate`: the room for (seed, index), or `None` when the
/// models do not fit. `identical` gives every item without a goal the same
/// kind and shape (docs/022).
pub fn generate(seed: u64, index: i32, identical: bool) -> Option<FuzzRoom> {
    let mut r = XorShift::new(seed.wrapping_mul(1_000_003).wrapping_add(index as u64));
    let w = r.next(8, 14);
    let h = r.next(5, 10);
    let (wu, hu) = (w as usize, h as usize);
    let mut walls = vec![vec![false; wu]; hu];
    for y in 0..h {
        for x in 0..w {
            walls[y as usize][x as usize] = y == 0 || x == 0 || y == h - 1 || x == w - 1;
        }
    }

    let openings = r.next(1, 3);
    for _ in 0..openings {
        let side = r.next(0, 4);
        if side < 2 {
            let y0 = r.next(1, h - 1);
            let len = r.next(1, 3);
            let mut k = 0;
            while k < len && y0 + k < h - 1 {
                walls[(y0 + k) as usize][if side == 0 { 0 } else { wu - 1 }] = false;
                k += 1;
            }
        } else {
            let x0 = r.next(1, w - 1);
            let len = r.next(1, 4);
            let mut k = 0;
            while k < len && x0 + k < w - 1 {
                walls[if side == 2 { 0 } else { hu - 1 }][(x0 + k) as usize] = false;
                k += 1;
            }
        }
    }

    for y in 1..hu - 1 {
        for x in 1..wu - 1 {
            walls[y][x] = r.chance(0.08);
        }
    }

    let ledges = r.next(0, 3);
    for _ in 0..ledges {
        let y = r.next(2, h - 1);
        let x0 = r.next(1, w - 1);
        let len = r.next(2, 5);
        let mut k = 0;
        while k < len && x0 + k < w - 1 {
            walls[y as usize][(x0 + k) as usize] = true;
            k += 1;
        }
    }

    let alive = r.chance(0.25);
    let fish_goal = if alive { "goal_alive" } else { "goal_escape" };
    let mut occupied = vec![vec![false; wu]; hu];
    let mut models: Vec<Placed> = Vec::new();

    let mut place =
        |r: &mut XorShift, key: char, kind: &str, shape: &[(i32, i32)], is_left: bool, goal: &str| -> bool {
            for _ in 0..60 {
                let ax = r.next(1, w - 1);
                let ay = r.next(1, h - 1);
                let cells: Vec<(i32, i32)> = shape.iter().map(|&(cx, cy)| (ax + cx, ay + cy)).collect();
                if cells.iter().all(|&(x, y)| {
                    x > 0
                        && y > 0
                        && x < w - 1
                        && y < h - 1
                        && !walls[y as usize][x as usize]
                        && !occupied[y as usize][x as usize]
                }) {
                    for &(x, y) in &cells {
                        occupied[y as usize][x as usize] = true;
                    }

                    models.push(Placed { key, kind: kind.to_string(), cells, is_left, goal: goal.to_string() });
                    return true;
                }
            }

            false
        };

    let is_left = r.chance(0.5);
    if !place(&mut r, 's', "fish_small", SMALL_FISH, is_left, fish_goal) {
        return None;
    }

    if r.chance(0.6) {
        let is_left = r.chance(0.5);
        if !place(&mut r, 'b', "fish_big", BIG_FISH, is_left, fish_goal) {
            return None;
        }
    }

    let mut items = r.next(0, 5);
    if alive && items == 0 {
        items = 1;
    }

    let mut shared_kind = "";
    let mut shared_shape: &[(i32, i32)] = &[];
    if identical {
        items = items.max(alive as i32 + 3);
        shared_kind = if r.chance(0.3) { "item_heavy" } else { "item_light" };
        shared_shape = ITEM_SHAPES[r.next(0, 3) as usize]; // the small ones, so several fit
    }

    for i in 0..items {
        let goal_out = alive && i == 0;
        let mut kind = if !goal_out && r.chance(0.3) { "item_heavy" } else { "item_light" };
        let mut shape = ITEM_SHAPES[r.next(0, ITEM_SHAPES.len() as i32) as usize];
        if identical && !goal_out {
            kind = shared_kind;
            shape = shared_shape;
        }

        let key = char::from(b'A' + i as u8);
        if !place(&mut r, key, kind, shape, true, if goal_out { "goal_out" } else { "goal_no" }) {
            return None;
        }
    }

    drop(place);
    Some(FuzzRoom { walls, models })
}

/// Groups violations by cause, in first-seen order (C# `GroupBy`).
fn add_all(findings: &mut Vec<Finding>, check: &str, violations: Vec<Violation>) {
    let mut groups: Vec<(Option<String>, Vec<Violation>)> = Vec::new();
    for v in violations {
        match groups.iter_mut().find(|(cause, _)| *cause == v.cause) {
            Some((_, list)) => list.push(v),
            None => groups.push((v.cause.clone(), vec![v])),
        }
    }

    for (cause, list) in groups {
        findings.push(Finding {
            check: check.to_string(),
            cause,
            message: format!("{}x, e.g. {}", list.len(), list[0].message),
        });
    }
}

/// Builds the level and its oracle graph; `None` where C# catches
/// `InvalidDataException` / `InvalidOperationException` (bad data, a room
/// dead or solved at load is handled by the caller, more states than the cap).
fn build(index: i32, room: &FuzzRoom, state_cap: usize) -> Option<(Arc<Level>, StateGraph)> {
    let json = room.to_json(&format!("fuzz{index}")).ok()?;
    let level = Arc::new(Level::build(&json).ok()?);
    let start = Room::new(Arc::clone(&level)).ok()?;
    if start.is_solved() || !start.is_solvable() {
        return None;
    }

    // A physics InvalidOperationException (Rust: a panic) is caught too.
    let explored = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        reference_bfs::explore(Arc::clone(&level), state_cap)
    }));
    match explored {
        Ok(Ok(graph)) => Some((level, graph)),
        _ => None,
    }
}

/// C# `MicroFuzzer.Evaluate`: runs everything on one room. `None` when the
/// room is unusable (overlaps, dead or solved at load, too big).
pub fn evaluate(index: i32, room: &FuzzRoom, state_cap: usize, keep_unsolvable: bool) -> Option<Case> {
    let (level, graph) = build(index, room, state_cap)?;

    let optimum = graph.optimum();
    let skip = match optimum {
        None => !keep_unsolvable,
        Some(o) => o < 2,
    };
    if skip {
        return None;
    }

    let mut findings = Vec::new();
    add_all(&mut findings, "admissible", micro_checks::admissible(&graph));
    add_all(&mut findings, "consistent", micro_checks::consistent(&graph));
    add_all(&mut findings, "reduction", micro_checks::reduction(&graph));
    add_all(&mut findings, "stuck", micro_checks::stuck(&graph));
    add_all(&mut findings, "stuck-detector", micro_checks::stuck_detector_agrees(&graph));
    add_all(&mut findings, "stuck-estimate", micro_checks::stuck_estimate(&graph));
    add_all(&mut findings, "symmetry", micro_checks::symmetry_sound(&graph));

    let mut plain_ok = true;
    for variant in variants() {
        let result = (variant.run)(&level);
        let failure = micro_checks::matrix(&level, optimum, variant, &result, false);
        if variant.id == "astar" {
            plain_ok = failure.is_none();
        }

        let Some(failure) = failure else { continue };

        // PO-PAIRWISE (docs/020): attributed by mechanism - only when plain A*,
        // the same search without the reduction, passed on this room.
        let cause = variant
            .known_bug
            .map(str::to_string)
            .or_else(|| (variant.id == "astar-pairwise" && plain_ok).then(|| "PO-PAIRWISE".to_string()));
        findings.push(Finding { check: format!("matrix:{}", variant.id), cause, message: failure });
    }

    Some(Case { index, room: room.clone(), optimum, states: graph.count(), findings })
}

/// C# `MicroFuzzer.Minimize`: shrinks a room while `still_fails` holds - drops
/// models (keeping one fish), then knocks out interior wall cells. Greedy, bounded.
pub fn minimize(mut room: FuzzRoom, still_fails: impl Fn(&FuzzRoom) -> bool, mut budget: i32) -> FuzzRoom {
    let mut progress = true;
    while progress && budget > 0 {
        progress = false;

        let mut i = room.models.len() as i32 - 1;
        while i >= 0 && budget > 0 {
            let fewer: Vec<Placed> =
                room.models.iter().enumerate().filter(|&(k, _)| k as i32 != i).map(|(_, m)| m.clone()).collect();
            if fewer.iter().any(|m| m.kind.starts_with("fish_")) {
                budget -= 1;
                let candidate = FuzzRoom { walls: room.walls.clone(), models: fewer };
                if still_fails(&candidate) {
                    room = candidate;
                    progress = true;
                }
            }

            i -= 1;
        }

        let mut y = 1;
        while y < room.height() - 1 && budget > 0 {
            let mut x = 1;
            while x < room.width() - 1 && budget > 0 {
                if room.walls[y][x] {
                    budget -= 1;
                    let mut walls = room.walls.clone();
                    walls[y][x] = false;
                    let candidate = FuzzRoom { walls, models: room.models.clone() };
                    if still_fails(&candidate) {
                        room = candidate;
                        progress = true;
                    }
                }

                x += 1;
            }

            y += 1;
        }
    }

    room
}

/// C# `MicroFuzzer.Run`: `count` room indices in parallel; results in index order.
pub fn run(seed: u64, start: i32, count: i32, state_cap: usize, identical: bool) -> Vec<Case> {
    let slots: Mutex<Vec<Option<Case>>> = Mutex::new(vec![None; count as usize]);
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= count as usize {
                        break;
                    }

                    let index = start + i as i32;
                    // Keep roughly one unsolvable room in four: they exercise exhaustion,
                    // but random rooms are mostly unsolvable and would crowd the rest out.
                    let case = generate(seed, index, identical)
                        .and_then(|room| evaluate(index, &room, state_cap, index % 4 == 0));
                    slots.lock().unwrap_or_else(|e| e.into_inner())[i] = case;
                }
            });
        }
    });

    slots.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().flatten().collect()
}
