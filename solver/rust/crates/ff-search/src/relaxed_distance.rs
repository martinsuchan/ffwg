//! Port of `RelaxedDistance.cs`: per-model lower bounds on "moves still
//! needed", precomputed once per level by BFS over a relaxed room that contains
//! only the immovable walls.
//!
//! The relaxation is sound because **fish swim, they do not climb**: a fish
//! needs no support and is never helped by an item - items can only ever be in
//! the way. So deleting every movable item can only make a fish's path
//! shorter, and the distance measured on the walls-only room never
//! overestimates the real one.
//!
//! Distances are indexed by (cell, facing), because moving against your facing
//! costs a move that gets you nowhere (`Unit::goLeft/goRight`).

use std::collections::{HashSet, VecDeque};

use ff_physics::{Dir, Level};

use crate::stuck_analysis::StuckAnalysis;

/// A walls-only distance table for one model: `(y * w + x) * 2 + facing`,
/// facing 0 = left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelaxedDistance {
    width: i32,
    height: i32,
    distance: Vec<i32>,
}

/// An output plug's cells (row-major cell indices) and the direction it lets a
/// fish out (C# `RelaxedDistance.Plug`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plug {
    pub cells: HashSet<i32>,
    pub dir: Dir,
}

impl RelaxedDistance {
    /// No way out (C# `int.MaxValue / 4`).
    pub const UNREACHABLE: i32 = i32::MAX / 4;

    /// Moves needed at best, from this anchor cell and facing.
    #[inline]
    pub fn at(&self, x: i32, y: i32, is_left: bool) -> i32 {
        if (x as u32) >= self.width as u32 || (y as u32) >= self.height as u32 {
            // Already crossing the border - it is on its way out for free.
            return 0;
        }

        self.distance[(((y * self.width) + x) * 2 + if is_left { 0 } else { 1 }) as usize]
    }

    /// The raw table, `(y * w + x) * 2 + facing` (facing 0 = left); not in C#,
    /// for checksums and exports.
    pub fn table(&self) -> &[i32] {
        &self.distance
    }

    /// Distance to being out of the room, for a model that leaves by the border
    /// (goal_escape / goal_out).
    ///
    /// `free_fall`: whether downward steps are free - true for a pushed item,
    /// which gravity moves at no cost in moves; false for a fish.
    ///
    /// `plugs`: output plugs at their declared cells (windoze's `spuntik`): a
    /// fish also leaves by pushing into one in its direction, one move from a
    /// cell next to it. `None` or empty for none.
    pub fn to_exit(
        level: &Level,
        model: usize,
        walls: &[bool],
        free_fall: bool,
        plugs: Option<&[Plug]>,
    ) -> RelaxedDistance {
        let (w, h) = (level.width, level.height);
        let mut sources: Vec<(i32, i32)> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if !StuckAnalysis::fits(level, model, walls, x, y) {
                    continue;
                }

                let cell = y * w + x;
                if StuckAnalysis::can_leave(level, model, walls, x, y) {
                    sources.push((cell * 2, 0));
                    sources.push((cell * 2 + 1, 0));
                    continue;
                }

                for plug in plugs.unwrap_or(&[]) {
                    if !pushes_only_into(level, model, walls, plug, x, y) {
                        continue;
                    }

                    // One move: the push itself. Sideways it has to face that way
                    // already (otherwise the move is a turn, which search adds).
                    if plug.dir != Dir::Right {
                        sources.push((cell * 2, 1));
                    }
                    if plug.dir != Dir::Left {
                        sources.push((cell * 2 + 1, 1));
                    }
                }
            }
        }

        search(level, model, walls, free_fall, sources)
    }

    /// The output plugs of a level, at their declared cells: `(model, plug)`.
    pub fn plugs(level: &Level) -> Vec<(usize, Plug)> {
        let mut plugs = Vec::new();
        for i in 0..level.model_count() {
            let def = &level.models[i];
            if def.out_dir == Dir::No {
                continue;
            }

            let mut cells = HashSet::new();
            for m in 0..def.shape.mark_x.len() {
                let cx = def.x as i32 + def.shape.mark_x[m] as i32;
                let cy = def.y as i32 + def.shape.mark_y[m] as i32;
                if (cx as u32) < level.width as u32 && (cy as u32) < level.height as u32 {
                    cells.insert(cy * level.width + cx);
                }
            }

            plugs.push((i, Plug { cells, dir: def.out_dir }));
        }

        plugs
    }

    /// Distance for a fish to stand at one anchor cell with one facing (the
    /// window optimiser's target). The same walls-only relaxation as
    /// [`RelaxedDistance::to_exit`], from a single source.
    pub fn to_cell(level: &Level, model: usize, walls: &[bool], x: i32, y: i32, is_left: bool) -> RelaxedDistance {
        let mut sources = Vec::new();
        if (x as u32) < level.width as u32
            && (y as u32) < level.height as u32
            && StuckAnalysis::fits(level, model, walls, x, y)
        {
            sources.push(((y * level.width + x) * 2 + if is_left { 0 } else { 1 }, 0));
        }

        search(level, model, walls, false, sources)
    }

    /// Cells permanently occupied by something that can never move - each
    /// level's room shape, plus any scenery welded to it (the non-mutable
    /// models at their declared positions).
    pub fn build_wall_grid(level: &Level) -> Vec<bool> {
        let mut walls = vec![false; (level.width * level.height) as usize];
        let mut mutable = vec![false; level.models.len()];
        for &i in level.mutable_models.iter() {
            mutable[i] = true;
        }

        for i in 0..level.model_count() {
            if mutable[i] {
                continue;
            }

            let def = &level.models[i];
            for m in 0..def.shape.mark_x.len() {
                let cx = def.x as i32 + def.shape.mark_x[m] as i32;
                let cy = def.y as i32 + def.shape.mark_y[m] as i32;
                if (cx as u32) < level.width as u32 && (cy as u32) < level.height as u32 {
                    walls[(cy * level.width + cx) as usize] = true;
                }
            }
        }

        walls
    }
}

/// A push in the plug's direction from this anchor meets the plug and no wall:
/// the walls-only reading of touchSpec's "blocked by exactly the plug".
fn pushes_only_into(level: &Level, model: usize, walls: &[bool], plug: &Plug, x: i32, y: i32) -> bool {
    let (dx, dy) = match plug.dir {
        Dir::Left => (-1, 0),
        Dir::Right => (1, 0),
        Dir::Up => (0, -1),
        _ => (0, 1),
    };

    let shape = &level.models[model].shape;
    let mut meets_plug = false;
    for m in 0..shape.mark_x.len() {
        let nx = x + shape.mark_x[m] as i32 + dx;
        let ny = y + shape.mark_y[m] as i32 + dy;
        if (nx as u32) >= level.width as u32 || (ny as u32) >= level.height as u32 {
            return false; // the border resists too
        }

        let n = ny * level.width + nx;
        if plug.cells.contains(&n) {
            meets_plug = true;
        } else if walls[n as usize] {
            return false;
        }
    }

    meets_plug
}

/// Backward 0-1 BFS from the source (node, cost) pairs, each at its own cost
/// (0 or 1). C# uses a `LinkedList<int>` as the deque: `AddFirst` / `AddLast` /
/// `RemoveFirst` are `push_front` / `push_back` / `pop_front` here, in the same
/// order, and the sources are stably sorted by cost like `OrderBy`.
fn search(
    level: &Level,
    model: usize,
    walls: &[bool],
    free_fall: bool,
    mut sources: Vec<(i32, i32)>,
) -> RelaxedDistance {
    let (w, h) = (level.width, level.height);
    let mut distance = vec![RelaxedDistance::UNREACHABLE; (w * h * 2) as usize];

    // 0-1 BFS: free-fall edges cost 0, everything else 1, so the cost-0 sources
    // go in before the cost-1 ones.
    let mut queue: VecDeque<i32> = VecDeque::new();
    sources.sort_by_key(|&(_, cost)| cost);
    for (node, cost) in sources {
        if distance[node as usize] <= cost {
            continue;
        }

        distance[node as usize] = cost;
        queue.push_back(node);
    }

    while let Some(node) = queue.pop_front() {
        let cost = distance[node as usize];
        let facing = node & 1;
        let cell = node >> 1;
        let (x, y) = (cell % w, cell / w);

        let mut relax = |px: i32, py: i32, pf: i32, edge: i32| {
            if (px as u32) >= w as u32 || (py as u32) >= h as u32 || !StuckAnalysis::fits(level, model, walls, px, py) {
                return;
            }

            let prev = ((py * w + px) * 2 + pf) as usize;
            if distance[prev] <= cost + edge {
                return;
            }

            distance[prev] = cost + edge;
            if edge == 0 {
                queue.push_front(prev as i32);
            } else {
                queue.push_back(prev as i32);
            }
        };

        // Predecessors: which (cell, facing) could have reached this one in one
        // move. Vertical moves keep facing.
        relax(x, y + 1, facing, 1); // came from below, moved up
        relax(x, y - 1, facing, 1); // came from above, moved down

        if free_fall {
            // An item never turns: it is shoved either way at the same price, so
            // both facing layers carry the same, facing-free distance (review C3).
            relax(x + 1, y, facing, 1); // shoved left
            relax(x - 1, y, facing, 1); // shoved right

            // Gravity: an item can arrive from above at no cost in moves.
            relax(x, y - 1, facing, 0);
        } else {
            // A fish only moves horizontally when already facing that way; a turn
            // changes facing without moving.
            if facing == 0 {
                relax(x + 1, y, 0, 1); // moved left while facing left
            } else {
                relax(x - 1, y, 1, 1); // moved right while facing right
            }
            relax(x, y, facing ^ 1, 1); // turned to face this way
        }
    }

    RelaxedDistance { width: w, height: h, distance }
}
