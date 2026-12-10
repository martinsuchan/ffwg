//! Port of `WorkHeuristic.cs` (`--work N`): a route-cost estimate that notices
//! what is in the way.
//!
//! [`ExitHeuristic`](crate::exit_heuristic::ExitHeuristic) measures the way out
//! with every movable item deleted - admissible, and on item-heavy levels far
//! too small to steer the search. This charges a toll instead: a step into
//! cells holding a movable item costs `1 + penalty` rather than 1. **Not
//! admissible**; a search using it is not optimal. Measured backwards from the
//! exits, so one pass serves every fish position sharing an item layout.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use ff_physics::{GoalKind, Level, Room};

use crate::stuck_analysis::StuckAnalysis;

#[derive(Clone, Debug)]
pub struct WorkHeuristic {
    width: i32,
    /// Per unit, `(y * w + x) * 2 + facing`; `None` = never has to leave.
    distance: Vec<Option<Vec<i32>>>,
    fish_model: Vec<usize>,
}

impl WorkHeuristic {
    /// No way out (C# `int.MaxValue / 4`).
    pub const UNREACHABLE: i32 = i32::MAX / 4;

    /// Roughly how much work both fish have left, items included.
    pub fn estimate(&self, room: &Room) -> i32 {
        let mut total = 0;
        for u in 0..self.distance.len() {
            let s = room.state(self.fish_model[u]);
            let Some(distance) = &self.distance[u] else { continue };
            if s.is_out {
                continue;
            }

            if !s.is_alive {
                return Self::UNREACHABLE;
            }

            let d = distance[((s.y as i32 * self.width + s.x as i32) * 2 + if s.is_left { 0 } else { 1 }) as usize];
            if d >= Self::UNREACHABLE {
                return Self::UNREACHABLE;
            }

            total += d;
        }

        total
    }

    /// Builds the tolled tables for the item layout in `room`.
    pub fn build(level: &Level, room: &Room, walls: &[bool], penalty: i32) -> WorkHeuristic {
        let (w, h) = (level.width, level.height);

        // Cells a movable item stands in right now.
        let mut occupied = vec![false; (w * h) as usize];
        for i in 0..level.model_count() {
            let s = room.state(i);
            if s.is_out || level.models[i].is_alive {
                continue;
            }

            let shape = &level.models[i].shape;
            for m in 0..shape.mark_x.len() {
                let cx = s.x as i32 + shape.mark_x[m] as i32;
                let cy = s.y as i32 + shape.mark_y[m] as i32;
                if (cx as u32) < w as u32 && (cy as u32) < h as u32 {
                    occupied[(cy * w + cx) as usize] = true;
                }
            }
        }

        // Only a fish that has to leave has a way out to measure (review C4).
        let mut distance = Vec::with_capacity(level.units.len());
        let mut fish_model = Vec::with_capacity(level.units.len());
        for unit in level.units.iter() {
            let model = unit.model;
            fish_model.push(model);
            distance.push(if matches!(level.models[model].goal, GoalKind::Escape | GoalKind::Out) {
                Some(tolled_distance(level, model, walls, &occupied, penalty))
            } else {
                None
            });
        }

        WorkHeuristic { width: w, distance, fish_model }
    }
}

/// `RelaxedDistance::to_exit`'s backward search with a variable step cost - so
/// a priority queue (Dijkstra with lazy deletion). C# uses .NET's
/// `PriorityQueue`, whose tie order differs from `BinaryHeap`'s; the final
/// distances of Dijkstra do not depend on tie order, so the tables are equal.
fn tolled_distance(level: &Level, model: usize, walls: &[bool], occupied: &[bool], penalty: i32) -> Vec<i32> {
    let (w, h) = (level.width, level.height);
    let mut distance = vec![WorkHeuristic::UNREACHABLE; (w * h * 2) as usize];
    let mut queue: BinaryHeap<Reverse<(i32, i32)>> = BinaryHeap::new();

    for y in 0..h {
        for x in 0..w {
            if !StuckAnalysis::fits(level, model, walls, x, y) || !StuckAnalysis::can_leave(level, model, walls, x, y) {
                continue;
            }

            for f in 0..2 {
                let node = (y * w + x) * 2 + f;
                distance[node as usize] = 0;
                queue.push(Reverse((0, node)));
            }
        }
    }

    while let Some(Reverse((cost, node))) = queue.pop() {
        if cost > distance[node as usize] {
            continue;
        }

        let facing = node & 1;
        let cell = node >> 1;
        let (x, y) = (cell % w, cell / w);

        // The move runs from the predecessor into THIS placement, so the toll is
        // whatever stands here.
        let step = 1 + if blocked(level, model, occupied, x, y) { penalty } else { 0 };

        let mut relax = |px: i32, py: i32, pf: i32| {
            if (px as u32) >= w as u32 || (py as u32) >= h as u32 || !StuckAnalysis::fits(level, model, walls, px, py) {
                return;
            }

            let prev = (py * w + px) * 2 + pf;
            if distance[prev as usize] <= cost + step {
                return;
            }

            distance[prev as usize] = cost + step;
            queue.push(Reverse((cost + step, prev)));
        };

        relax(x, y + 1, facing);
        relax(x, y - 1, facing);
        if facing == 0 {
            relax(x + 1, y, 0);
        } else {
            relax(x - 1, y, 1);
        }

        relax(x, y, facing ^ 1);
    }

    distance
}

fn blocked(level: &Level, model: usize, occupied: &[bool], x: i32, y: i32) -> bool {
    let shape = &level.models[model].shape;
    for m in 0..shape.mark_x.len() {
        let cx = x + shape.mark_x[m] as i32;
        let cy = y + shape.mark_y[m] as i32;
        if (cx as u32) < level.width as u32
            && (cy as u32) < level.height as u32
            && occupied[(cy * level.width + cx) as usize]
        {
            return true;
        }
    }

    false
}
