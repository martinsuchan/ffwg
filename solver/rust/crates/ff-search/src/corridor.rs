//! Corridor search (solver/docs/044): A* on a copy of a level narrowed to the
//! cells a known solution uses.
//!
//! [`Corridor::build`] replays a solution and records every cell a fish or a
//! moving item occupies in *any* physics round: the level-file positions before
//! the load-time settle, every round of that settle, and every round of every
//! move (so each cell an item falls through counts, which a per-move trace never
//! shows). That set is grown by `margin` cells in all 8 directions and its holes
//! are filled (cells that cannot reach the grid's edge without crossing it).
//!
//! The corridor may only *restrict* the level, never change its physics:
//! - An item the solution never moves, lying wholly outside the region, becomes
//!   `item_fixed` only if it is supported: some cell of it rests directly on an
//!   immovable model of the level (or the grid's bottom edge) or on another
//!   frozen item (a fixed point). Such an item cannot fall in the level either.
//! - Kept = the region plus the level-file cells of every model still movable,
//!   closed downward: below every kept cell, the column stays open down to the
//!   first immovable or frozen cell (or the bottom). Everything else that is
//!   free at the level-file positions becomes wall.
//!
//! So every cell a movable object can reach in the corridor is kept, and a fall
//! through kept cells ends where it ends in the level. A move legal in the
//! corridor has the same outcome in the level; the corridor only blocks some
//! moves (into the new wall, or pushing a frozen item). The answer is still
//! replayed on the level as a safety net.
//!
//! The result is a heuristic, not a proof: a shorter solution that leaves the
//! corridor is not ruled out, so the corridor's optimum is never a bound for the
//! level.
//! Model indices are kept (the new wall is appended last), so the solution's
//! symbols mean the same on both levels; [`Corridor::build`] checks that the
//! solution replays identically on both before it returns.

use std::collections::VecDeque;
use std::sync::Arc;

use ff_physics::{GoalKind, Level, LevelJson, ModelJson, Room};

/// A level narrowed to a corridor around one solution. See the module docs.
#[derive(Debug)]
pub struct Corridor {
    /// The corridor level: `<level>-corridor`, `source_level` = the level.
    pub json: LevelJson,

    /// [`Level::build`] of [`Corridor::json`].
    pub level: Arc<Level>,

    pub margin: i32,

    pub width: i32,

    pub height: i32,

    /// Cells (row-major) occupied in some round by a fish or a moving item.
    pub visited: Vec<bool>,

    /// `visited` grown by `margin` (Chebyshev) with its holes filled.
    pub region: Vec<bool>,

    /// What stays open: `region` plus the level-file cells of every movable
    /// model that is not frozen, closed downward to the first immovable or
    /// frozen cell. Cells outside it that are free at the level-file positions
    /// are the new wall.
    pub kept: Vec<bool>,

    /// Water cells of the level: not covered by an immovable model at the
    /// level-file positions, and 4-connected to a fish's start cells.
    pub water_cells: usize,

    /// The water cells that are kept.
    pub kept_water_cells: usize,

    /// Movable models that are not fish.
    pub items: usize,

    /// Of those, the ones the solution moves (or the load-time settle does).
    pub moved_items: usize,

    /// Models turned into `item_fixed` (indices of the original level).
    pub frozen: Vec<usize>,

    /// Cells of the new wall model (0 = no model appended).
    pub wall_cells: usize,
}

impl Corridor {
    /// Builds the corridor of `level` (whose file is `json`) around `moves`,
    /// which must solve it. Errors if `margin` is negative, `moves` does not
    /// solve the level, or the solution does not replay identically on the
    /// corridor (a bug in the region, not a property of the level).
    pub fn build(json: &LevelJson, level: &Arc<Level>, moves: &str, margin: i32) -> Result<Corridor, String> {
        if margin < 0 {
            return Err(format!("corridor margin must be 0 or more (got {margin})"));
        }

        let (width, height) = (level.width, level.height);
        let cells = (width.max(0) as usize) * (height.max(0) as usize);
        let index = |x: i32, y: i32| -> Option<usize> {
            if (x as u32) < (width as u32) && (y as u32) < (height as u32) {
                Some((y * width + x) as usize)
            } else {
                None
            }
        };

        let count = level.model_count();
        let mut is_fish = vec![false; count];
        for unit in level.units.iter() {
            is_fish[unit.model] = true;
        }

        // 1. Replay, observing every round.
        let mobile: &[usize] = &level.mutable_models;
        let mut seen: Vec<Vec<bool>> = vec![vec![false; cells]; mobile.len()];
        let mut moved: Vec<bool> = mobile.iter().map(|&m| is_fish[m]).collect();
        {
            let mut observe = |room: &Room| {
                for (k, &m) in mobile.iter().enumerate() {
                    let state = room.state(m);
                    let def = &level.models[m];
                    if state.x != def.x || state.y != def.y || state.is_out || state.is_lost {
                        moved[k] = true;
                    }

                    if state.is_lost {
                        continue;
                    }

                    let shape = &def.shape;
                    for j in 0..shape.mark_count() {
                        let cx = state.x as i32 + shape.mark_x[j] as i32;
                        let cy = state.y as i32 + shape.mark_y[j] as i32;
                        if let Some(i) = index(cx, cy) {
                            seen[k][i] = true;
                        }
                    }
                }
            };

            let mut room = Room::new_observed(Arc::clone(level), &mut observe).map_err(|e| e.to_string())?;
            for (i, symbol) in moves.chars().enumerate() {
                if !room.apply_move_observed(symbol, &mut observe) {
                    return Err(format!(
                        "{}: the corridor's solution fails: move {i} ('{symbol}') is not possible",
                        level.name
                    ));
                }
            }

            if !room.is_solved() {
                return Err(format!("{}: the corridor's solution plays out unsolved", level.name));
            }
        }

        // 2. visited -> grown -> region (holes filled).
        let mut visited = vec![false; cells];
        for (k, cells_of) in seen.iter().enumerate() {
            if moved[k] {
                for (v, &s) in visited.iter_mut().zip(cells_of) {
                    *v |= s;
                }
            }
        }

        let mut grown = vec![false; cells];
        for y in 0..height {
            for x in 0..width {
                if !visited[(y * width + x) as usize] {
                    continue;
                }

                for gy in (y - margin).max(0)..=(y + margin).min(height - 1) {
                    for gx in (x - margin).max(0)..=(x + margin).min(width - 1) {
                        grown[(gy * width + gx) as usize] = true;
                    }
                }
            }
        }

        // Outside = reachable from the grid's edge through cells outside `grown`.
        let mut outside = vec![false; cells];
        let mut queue = VecDeque::new();
        for y in 0..height {
            for x in 0..width {
                let edge = x == 0 || y == 0 || x == width - 1 || y == height - 1;
                let i = (y * width + x) as usize;
                if edge && !grown[i] {
                    outside[i] = true;
                    queue.push_back((x, y));
                }
            }
        }
        flood(&mut queue, &mut outside, width, height, |i| !grown[i]);
        let region: Vec<bool> = outside.iter().map(|&o| !o).collect();

        // Cells at the level-file positions: every model, and the immovable ones.
        let mut occupied = vec![false; cells];
        let mut wall = vec![false; cells];
        let mut fish_cells = Vec::new();
        for m in 0..count {
            let immovable = mobile.binary_search(&m).is_err();
            for (cx, cy) in model_cells(level, m) {
                if let Some(i) = index(cx, cy) {
                    occupied[i] = true;
                    wall[i] |= immovable;
                    if is_fish[m] {
                        fish_cells.push((cx, cy));
                    }
                }
            }
        }

        // 3. Frozen items: never moved, not a fish or plug, no goal, wholly
        // outside the region, and supported by immovable models or other frozen
        // items (a fixed point), so they cannot fall in the level either.
        let mut out = json.clone();
        let mut items = 0;
        let mut moved_items = 0;
        let mut candidates = Vec::new();
        for (k, &m) in mobile.iter().enumerate() {
            if is_fish[m] {
                continue;
            }

            items += 1;
            if moved[k] {
                moved_items += 1;
                continue;
            }

            let def = &level.models[m];
            if def.kind.starts_with("output_") || def.goal != GoalKind::No {
                continue;
            }

            let mut inside_cells = model_cells(level, m).filter_map(|(cx, cy)| index(cx, cy)).peekable();
            if inside_cells.peek().is_none() {
                continue;
            }

            if inside_cells.all(|i| !region[i]) {
                candidates.push(m);
            }
        }

        // `solid` = cells of immovable models, then also of frozen items.
        let mut solid = wall.clone();
        let mut is_frozen = vec![false; count];
        loop {
            let mut changed = false;
            for &m in &candidates {
                if is_frozen[m] || !is_supported(level, m, &solid) {
                    continue;
                }

                is_frozen[m] = true;
                changed = true;
                for (cx, cy) in model_cells(level, m) {
                    if let Some(i) = index(cx, cy) {
                        solid[i] = true;
                    }
                }
            }

            if !changed {
                break;
            }
        }

        let frozen: Vec<usize> = (0..count).filter(|&m| is_frozen[m]).collect();
        for &m in &frozen {
            out.models[m].kind = "item_fixed".to_string();
        }

        // Kept: the region plus every still-movable model's level-file cells,
        // closed downward to the first solid cell (falls never leave it).
        let mut kept = region.clone();
        for &m in mobile {
            if is_frozen[m] {
                continue;
            }

            for (cx, cy) in model_cells(level, m) {
                if let Some(i) = index(cx, cy) {
                    kept[i] = true;
                }
            }
        }

        for x in 0..width {
            let mut open_above = false;
            for y in 0..height {
                let i = (y * width + x) as usize;
                if solid[i] {
                    open_above = false;
                } else if kept[i] || open_above {
                    kept[i] = true;
                    open_above = true;
                }
            }
        }

        // 4. New wall: not kept and free at the level-file positions.
        let mut shape = String::with_capacity(cells + height.max(0) as usize);
        let mut wall_cells = 0;
        for y in 0..height {
            for x in 0..width {
                let i = (y * width + x) as usize;
                if !kept[i] && !occupied[i] {
                    shape.push('X');
                    wall_cells += 1;
                } else {
                    shape.push('.');
                }
            }

            shape.push('\n');
        }

        if wall_cells > 0 {
            out.models.push(ModelJson {
                kind: "item_fixed".to_string(),
                x: 0,
                y: 0,
                shape,
                goal: "goal_no".to_string(),
                is_left: false,
            });
        }

        // 5. Name and origin.
        out.name = format!("{}-corridor", level.name);
        out.source_level = Some(level.name.clone());

        // 7. Statistics: water = non-wall cells 4-connected to the fish.
        let mut water = vec![false; cells];
        let mut queue = VecDeque::new();
        for (x, y) in fish_cells {
            let i = (y * width + x) as usize;
            if !water[i] {
                water[i] = true;
                queue.push_back((x, y));
            }
        }
        flood(&mut queue, &mut water, width, height, |i| !wall[i]);
        let water_cells = water.iter().filter(|&&w| w).count();
        let kept_water_cells = water.iter().zip(&kept).filter(|&(&w, &r)| w && r).count();

        // 6. The guard.
        let corridor_level = Arc::new(Level::build(&out).map_err(|e| e.to_string())?);
        verify_replay(level, &corridor_level, moves)?;

        Ok(Corridor {
            json: out,
            level: corridor_level,
            margin,
            width,
            height,
            visited,
            region,
            kept,
            water_cells,
            kept_water_cells,
            items,
            moved_items,
            frozen,
            wall_cells,
        })
    }

    /// Whether (x, y) is kept open (false outside the grid).
    pub fn contains(&self, x: i32, y: i32) -> bool {
        (x as u32) < (self.width as u32)
            && (y as u32) < (self.height as u32)
            && self.kept[(y * self.width + x) as usize]
    }

    /// Whether (x, y) was occupied by a fish or a moving item in some round.
    pub fn was_visited(&self, x: i32, y: i32) -> bool {
        (x as u32) < (self.width as u32)
            && (y as u32) < (self.height as u32)
            && self.visited[(y * self.width + x) as usize]
    }
}

/// The corridor's guard: `moves` replays on `original` and `corridor` with the
/// same outcome per move and, after the load and after every move, the same
/// x, y, out, lost and alive for every model of the original; both end Solved.
/// The error names the first move where they part.
pub fn verify_replay(original: &Arc<Level>, corridor: &Arc<Level>, moves: &str) -> Result<(), String> {
    let mut a = Room::new(Arc::clone(original)).map_err(|e| e.to_string())?;
    let mut b = Room::new(Arc::clone(corridor)).map_err(|e| format!("corridor level: {e}"))?;
    let name = &original.name;
    compare(&a, &b, "after the load")?;
    for (i, symbol) in moves.chars().enumerate() {
        let (ok_a, ok_b) = (a.apply_move(symbol), b.apply_move(symbol));
        if ok_a != ok_b {
            return Err(format!(
                "{name}: corridor guard failed at move {i} ('{symbol}'): possible on the {} only",
                if ok_a { "original" } else { "corridor" }
            ));
        }

        if !ok_a {
            return Err(format!("{name}: corridor guard: move {i} ('{symbol}') is not possible"));
        }

        compare(&a, &b, &format!("at move {i} ('{symbol}')"))?;
    }

    if !a.is_solved() || !b.is_solved() {
        return Err(format!(
            "{name}: corridor guard failed: the solution ends {} on the original, {} on the corridor",
            if a.is_solved() { "solved" } else { "unsolved" },
            if b.is_solved() { "solved" } else { "unsolved" }
        ));
    }

    Ok(())
}

fn compare(a: &Room, b: &Room, at: &str) -> Result<(), String> {
    for m in 0..a.model_count() {
        let (s, t) = (a.state(m), b.state(m));
        let key = |s: &ff_physics::ModelState| (s.x, s.y, s.is_out, s.is_lost, s.is_alive);
        if key(s) != key(t) {
            return Err(format!(
                "{}: corridor guard failed {at}: model {m} ({}) is (x,y,out,lost,alive) {:?} on the original, {:?} on the corridor",
                a.level().name,
                a.level().models[m].kind,
                key(s),
                key(t)
            ));
        }
    }

    Ok(())
}

/// Whether model `m`, at its level-file position, rests on something that can
/// never move: some cell of it has, directly below, a `solid` cell (not its
/// own) or the grid's bottom edge (the border).
pub fn is_supported(level: &Level, m: usize, solid: &[bool]) -> bool {
    let (width, height) = (level.width, level.height);
    let own: Vec<(i32, i32)> = model_cells(level, m).collect();
    own.iter().any(|&(x, y)| {
        let below = (x, y + 1);
        if own.contains(&below) || (x as u32) >= (width as u32) || y + 1 < 0 {
            return false;
        }

        below.1 >= height || solid[(below.1 * width + x) as usize]
    })
}

/// The cells of model `m` at its level-file position (possibly outside the grid).
pub fn model_cells(level: &Level, m: usize) -> impl Iterator<Item = (i32, i32)> + '_ {
    let def = &level.models[m];
    let shape = &def.shape;
    (0..shape.mark_count()).map(move |j| (def.x as i32 + shape.mark_x[j] as i32, def.y as i32 + shape.mark_y[j] as i32))
}

/// 4-neighbour flood fill from the queued cells (already marked) into cells
/// where `open(index)` holds.
fn flood(queue: &mut VecDeque<(i32, i32)>, mark: &mut [bool], width: i32, height: i32, open: impl Fn(usize) -> bool) {
    while let Some((x, y)) = queue.pop_front() {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (x + dx, y + dy);
            if (nx as u32) >= (width as u32) || (ny as u32) >= (height as u32) {
                continue;
            }

            let i = (ny * width + nx) as usize;
            if !mark[i] && open(i) {
                mark[i] = true;
                queue.push_back((nx, ny));
            }
        }
    }
}
