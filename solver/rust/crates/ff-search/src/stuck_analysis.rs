//! Port of `StuckAnalysis.cs`: which models can never move again from a given
//! room state, and what that leaves the fish able to reach.
//!
//! This is the analysis [`LevelReduction`](crate::level_reduction::LevelReduction)
//! runs once on a level's opening position, lifted so it can run on any state.
//! The rule is the same and so is the reason it is sound: grow the set of models
//! that *might* move, starting from none, and whatever is left over cannot move
//! whatever happens next. "Might move" is answered **without assuming anything
//! about where the other items or the fish end up** - a fish's reach is measured
//! with every mobile item deleted, and a mobile item is assumed able to stand
//! anywhere it fits. Both are deliberate over-approximations, so the analysis
//! can only ever call something mobile that is not, never the reverse.
//!
//! A model this reports as stuck is scenery from here on, so treating its cells
//! as wall is exact, not optimistic - and if the fish then has no route to any
//! border, the state has no solution and can be dropped outright.
//!
//! See solver/docs/012 for the measurements, and for the two bugs found in the
//! start-state version while lifting it: a push is a chain and the body that
//! lands on the model being shoved need not be the fish's, and the geometry has
//! to come from the settled room rather than the level file.
//!
//! # Per-level caches (deviation from C#)
//!
//! C# keeps the per-model faces and shape classes in `ConditionalWeakTable`s
//! keyed by the `Level` object, filled on the first analysis of a level. Here
//! they are a plain value, [`ShapeTables`], built once per level by
//! [`ShapeTables::new`] and passed in by whoever runs many analyses (the stuck
//! detector keeps one next to its fixed-solid grid). The one-off entry point
//! [`StuckAnalysis::mobile`] builds a fresh one per call. The tables depend on
//! the shapes only, so the results are identical either way.
//!
//! # Iteration order
//!
//! C# uses `HashSet`s only for membership (the push chain's visited set, the
//! face computation's cell set) and a `Dictionary` whose ids are handed out in
//! insertion order (shape classes), so no result depends on hash iteration
//! order. The Rust port replaces the visited `HashSet<int>` by a `Vec<bool>`
//! indexed by model (same `Add` semantics) and the `string` shape keys by the
//! mark list itself; every loop runs in the C# order.

use ff_physics::{Dir, GoalKind, Level, Room, Weight};
use std::collections::HashMap;
use std::collections::VecDeque;

/// The four directions as (dx, dy), in the analysis's order: 0 left, 1 right,
/// 2 up, 3 down - paired so that `d ^ 1` is the opposite.
const DIRS: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

/// Where a model that might move could be standing when it does the shoving
/// (C# `bool[]?` with the `Anywhere` sentinel).
enum Reach {
    /// Not a pusher (C# `null`).
    None,
    /// "Wherever it fits": the placements are not listed but tested on demand
    /// ([`StuckAnalysis::fits`]), because `pusher_lands_on` only ever asks about
    /// the few anchors that would land on its target. Building the full map per
    /// model per pass was most of the analysis's cost (docs/020).
    Anywhere,
    /// The anchors a fish can swim to from where it is.
    Cells(Vec<bool>),
}

/// The shape-only tables the analysis needs: per model and direction its face
/// (C# `Faces`), and per model a shape class (C# `ShapeClasses`). Depends on
/// the shapes only, so build it once per level and reuse it (C# caches both
/// per `Level` in a `ConditionalWeakTable`).
#[derive(Clone, Debug)]
pub struct ShapeTables {
    /// `faces[model][d]`: indices of the shape's marks with no mark of the same
    /// shape one step in direction `d` (0 left, 1 right, 2 up, 3 down).
    faces: Vec<[Vec<usize>; 4]>,
    /// Per model, a small id shared by every model with exactly the same shape
    /// (the same marks, in the same order).
    shape_class: Vec<usize>,
}

impl ShapeTables {
    /// Builds both tables for the level's real models (the border excluded).
    pub fn new(level: &Level) -> ShapeTables {
        let n = level.model_count();

        // ShapeClasses: ids in first-seen order, keyed by the marks in order.
        let mut ids: HashMap<Vec<(i8, i8)>, usize> = HashMap::new();
        let mut shape_class = vec![0usize; n];
        for i in 0..n {
            let shape = &level.models[i].shape;
            let key: Vec<(i8, i8)> = (0..shape.mark_x.len()).map(|m| (shape.mark_x[m], shape.mark_y[m])).collect();
            let next = ids.len();
            shape_class[i] = *ids.entry(key).or_insert(next);
        }

        // Faces.
        let mut faces = Vec::with_capacity(n);
        for i in 0..n {
            let shape = &level.models[i].shape;
            let marks = shape.mark_x.len();
            let has = |x: i32, y: i32| (0..marks).any(|m| shape.mark_x[m] as i32 == x && shape.mark_y[m] as i32 == y);
            let face = |d: usize| -> Vec<usize> {
                let (dx, dy) = DIRS[d];
                (0..marks).filter(|&m| !has(shape.mark_x[m] as i32 + dx, shape.mark_y[m] as i32 + dy)).collect()
            };
            faces.push([face(0), face(1), face(2), face(3)]);
        }

        ShapeTables { faces, shape_class }
    }

    /// The marks of `model`'s face in direction `d` (0 left, 1 right, 2 up, 3 down).
    pub fn face(&self, model: usize, d: usize) -> &[usize] {
        &self.faces[model][d]
    }

    /// The shape class of `model`.
    pub fn shape_class(&self, model: usize) -> usize {
        self.shape_class[model]
    }
}

/// Port of the static class `StuckAnalysis` (associated functions only).
#[derive(Debug)]
pub struct StuckAnalysis;

impl StuckAnalysis {
    /// Models that might still move. Everything else is scenery from here on.
    /// Indexed by model (length `level.models.len()`); the border is never set.
    ///
    /// `fish_anywhere`: whether a fish is assumed able to stand anywhere it
    /// fits, rather than only where it could swim to from where it is now.
    /// False is stronger and is right for a one-off analysis of a single
    /// position: a fish sealed in a pocket cannot push what is outside it. True
    /// makes the answer depend on the items alone, which is what lets a caller
    /// cache it per item arrangement instead of per state. It is also strictly
    /// more cautious.
    ///
    /// Builds the level's [`ShapeTables`] on every call; a caller that runs
    /// many analyses should keep one and use [`StuckAnalysis::mobile_with`].
    pub fn mobile(level: &Level, room: &Room, fish_anywhere: bool) -> Vec<bool> {
        let tables = ShapeTables::new(level);
        Self::mobile_with(level, room, fish_anywhere, &tables, None).0
    }

    /// C# `Mobile(level, room, fishAnywhere, fixedSolid, out solid)`: returns
    /// `(mobile, solid)`, where `solid` is [`StuckAnalysis::solid_cells`] of
    /// the answer.
    ///
    /// `fixed_solid`: [`StuckAnalysis::fixed_solid`] for this level, if the
    /// caller keeps it: the cells of the models that can never move, which are
    /// the same in every state and most of what each pass would otherwise redraw.
    pub fn mobile_with(
        level: &Level,
        room: &Room,
        fish_anywhere: bool,
        tables: &ShapeTables,
        fixed_solid: Option<&[bool]>,
    ) -> (Vec<bool>, Vec<bool>) {
        let n = level.models.len();
        let count = level.model_count();
        let mut mobile = vec![false; n];
        let mut gone = vec![false; n];

        for i in 0..count {
            gone[i] = room.state(i).is_out;
        }

        // A living fish is the thing that moves. A dead one is just an item that
        // happens to be fish-shaped: it can be shoved, and it can shove, but it
        // cannot decide to go anywhere.
        for unit in level.units.iter() {
            if room.state(unit.model).is_alive && !gone[unit.model] {
                mobile[unit.model] = true;
            }
        }

        // An output plug with capacity left (windoze's spuntik) is an exit: it is
        // never scenery while it can still let a fish out.
        for i in 0..count {
            let plug = room.state(i);
            if !gone[i] && plug.out_dir != Dir::No && plug.out_capacity > 0 {
                mobile[i] = true;
            }
        }

        // Models the type rules alone prove immobile can never join the set.
        let mut can_ever_move = vec![false; n];
        for &i in level.mutable_models.iter() {
            can_ever_move[i] = true;
        }

        let mut type_immovable = vec![false; n];
        for i in 0..count {
            type_immovable[i] = !can_ever_move[i];
        }

        // Only for models that could join the set (C# leaves the others null;
        // they are never read).
        let mut support_of: Vec<Vec<usize>> = vec![Vec::new(); count];
        for i in 0..count {
            if mobile[i] || gone[i] || !can_ever_move[i] {
                continue;
            }

            support_of[i] = neighbours(level, room, i, 0, 1);

            // With the fish anywhere, where they actually are must not matter -
            // and it would, through support (docs/020). Dropping living fish as
            // supports is sound.
            if fish_anywhere {
                support_of[i].retain(|&m| !(mobile[m] && level.models[m].is_alive));
            }
        }

        let strongest = strongest_fish(level, room);

        let mut changed = true;
        let mut solid: Vec<bool> = Vec::new();
        let mut tried = vec![false; count];
        let mut chain = vec![false; n];
        while changed {
            changed = false;
            solid = match fixed_solid {
                None => Self::solid_cells(level, room, &mobile),
                Some(fixed) => mutable_solid(level, room, &mobile, fixed),
            };
            let reachable = pusher_reachability(level, room, &solid, &mobile, &gone, fish_anywhere);

            for i in 0..count {
                if mobile[i]
                    || gone[i]
                    || !can_ever_move[i]
                    || !might_move(
                        level,
                        room,
                        &type_immovable,
                        &solid,
                        &reachable,
                        &support_of[i],
                        &mobile,
                        &gone,
                        strongest,
                        i,
                        tables,
                        &mut tried,
                        &mut chain,
                    )
                {
                    continue;
                }

                mobile[i] = true;
                changed = true;

                // Free its cells at once rather than at the next pass, so the
                // rest of this pass already sees the room it leaves behind. The
                // rule is monotone, so the fixpoint is the same in any order
                // (docs/021).
                let shape = &level.models[i].shape;
                let at = room.state(i);
                for m in 0..shape.mark_x.len() {
                    let cx = at.x as i32 + shape.mark_x[m] as i32;
                    let cy = at.y as i32 + shape.mark_y[m] as i32;
                    if (cx as u32) < level.width as u32 && (cy as u32) < level.height as u32 {
                        solid[(cy * level.width + cx) as usize] = false;
                    }
                }
            }
        }

        (mobile, solid)
    }

    /// The cells of every model that can never move (the room's walls among
    /// them) - the part of [`StuckAnalysis::solid_cells`] that is the same in
    /// every state of a level.
    pub fn fixed_solid(level: &Level, room: &Room) -> Vec<bool> {
        let mut mutable = vec![false; level.models.len()];
        for &i in level.mutable_models.iter() {
            mutable[i] = true;
        }

        let mut all = vec![false; level.models.len()];
        let count = level.model_count();
        all[..count].copy_from_slice(&mutable[..count]);

        Self::solid_cells(level, room, &all)
    }

    /// Cells nothing can ever vacate: the room itself plus everything standing
    /// where it will stand forever. Models already out of the room occupy
    /// nothing. `mobile` is indexed by model.
    pub fn solid_cells(level: &Level, room: &Room, mobile: &[bool]) -> Vec<bool> {
        let mut solid = vec![false; (level.width * level.height) as usize];
        for i in 0..level.model_count() {
            if mobile[i] || room.state(i).is_out {
                continue;
            }

            paint(level, room, i, &mut solid);
        }

        solid
    }

    /// Anchors from which this model could still get out of the room, given
    /// cells that will never clear (row-major, `y * width + x`). Plain
    /// connectivity: a fish needs no support, and everything not in `solid`
    /// can in principle be gone by the time it swims through.
    pub fn can_still_leave(level: &Level, _room: &Room, solid: &[bool], model: usize) -> Vec<bool> {
        let (w, h) = (level.width, level.height);
        let mut seen = vec![false; (w * h) as usize];
        let mut queue: VecDeque<i32> = VecDeque::new();

        for y in 0..h {
            for x in 0..w {
                let c = (y * w + x) as usize;
                if seen[c] || !Self::fits(level, model, solid, x, y) || !Self::can_leave(level, model, solid, x, y) {
                    continue;
                }

                seen[c] = true;
                queue.push_back(y * w + x);
            }
        }

        flood(level, model, solid, &mut seen, &mut queue);
        seen
    }

    /// The model's whole shape sits on cells that are not solid.
    #[inline]
    pub fn fits(level: &Level, model: usize, solid: &[bool], x: i32, y: i32) -> bool {
        let shape = &level.models[model].shape;
        for m in 0..shape.mark_x.len() {
            let cx = x + shape.mark_x[m] as i32;
            let cy = y + shape.mark_y[m] as i32;
            if (cx as u32) >= level.width as u32 || (cy as u32) >= level.height as u32 {
                return false;
            }

            if solid[(cy * level.width + cx) as usize] {
                return false;
            }
        }

        true
    }

    /// From this anchor the model would walk out of the room by itself - the
    /// walls-only reading of `MarkMask::getBorderDir()`: it touches an edge,
    /// and nothing solid blocks the way off it. (C# has three identical copies,
    /// in RelaxedDistance, WorkHeuristic and here; the port keeps this one.)
    pub fn can_leave(level: &Level, model: usize, solid: &[bool], x: i32, y: i32) -> bool {
        let shape = &level.models[model].shape;
        let (w, h) = (level.width, level.height);

        for (dx, dy) in DIRS {
            let mut touches_that_edge = false;
            let mut blocked = false;

            for m in 0..shape.mark_x.len() {
                let cx = x + shape.mark_x[m] as i32;
                let cy = y + shape.mark_y[m] as i32;
                touches_that_edge |= if dx < 0 {
                    cx == 0
                } else if dx > 0 {
                    cx == w - 1
                } else if dy < 0 {
                    cy == 0
                } else {
                    cy == h - 1
                };

                let (nx, ny) = (cx + dx, cy + dy);
                // Out of bounds is the border, which never blocks a model that
                // is leaving; only a solid cell does.
                if (nx as u32) < w as u32 && (ny as u32) < h as u32 && solid[(ny * w + nx) as usize] {
                    blocked = true;
                    break;
                }
            }

            if touches_that_edge && !blocked {
                return true;
            }
        }

        false
    }
}

/// Marks a model's in-room cells as solid.
fn paint(level: &Level, room: &Room, model: usize, solid: &mut [bool]) {
    let shape = &level.models[model].shape;
    let at = room.state(model);
    for m in 0..shape.mark_x.len() {
        let cx = at.x as i32 + shape.mark_x[m] as i32;
        let cy = at.y as i32 + shape.mark_y[m] as i32;
        if (cx as u32) < level.width as u32 && (cy as u32) < level.height as u32 {
            solid[(cy * level.width + cx) as usize] = true;
        }
    }
}

/// `solid_cells`, starting from `fixed_solid` and adding only the models that can move.
fn mutable_solid(level: &Level, room: &Room, mobile: &[bool], fixed_solid: &[bool]) -> Vec<bool> {
    let mut solid = fixed_solid.to_vec();
    for &i in level.mutable_models.iter() {
        if mobile[i] || room.state(i).is_out {
            continue;
        }

        paint(level, room, i, &mut solid);
    }

    solid
}

/// Breadth-first flood over anchors that fit (left, right, up, down), shared by
/// `can_still_leave` and `swim_reach` (C#'s two identical local `Step` loops).
fn flood(level: &Level, model: usize, solid: &[bool], seen: &mut [bool], queue: &mut VecDeque<i32>) {
    let (w, h) = (level.width, level.height);
    while let Some(cell) = queue.pop_front() {
        let (x, y) = (cell % w, cell / w);
        for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            if (nx as u32) >= w as u32 || (ny as u32) >= h as u32 {
                continue;
            }

            let next = ny * w + nx;
            if seen[next as usize] || !StuckAnalysis::fits(level, model, solid, nx, ny) {
                continue;
            }

            seen[next as usize] = true;
            queue.push_back(next);
        }
    }
}

/// Whether this model could join the mobile set on this pass.
fn might_move(
    level: &Level,
    room: &Room,
    type_immovable: &[bool],
    solid: &[bool],
    reachable: &[Reach],
    support_of: &[usize],
    mobile: &[bool],
    gone: &[bool],
    strongest: Weight,
    model: usize,
    tables: &ShapeTables,
    tried: &mut [bool],
    chain: &mut [bool],
) -> bool {
    // Anything holding it up that might move could drop it.
    if support_of.iter().any(|&s| mobile[s]) {
        return true;
    }

    // Resting on nothing at all would mean falling.
    if support_of.is_empty() {
        return true;
    }

    // Anything already on the move could come to rest against it and shove.
    // Direction first: whether the chain in front of the model can give way
    // does not depend on who pushes (docs/020).
    for (d, &(dx, dy)) in DIRS.iter().enumerate() {
        chain.fill(false);
        let mut heaviest = Weight::None;
        if !can_shift_chain(level, room, type_immovable, mobile, gone, model, dx, dy, chain, &mut heaviest) {
            continue;
        }

        tried.fill(false);
        for pusher in 0..level.model_count() {
            if pusher == model || !mobile[pusher] || gone[pusher] {
                continue;
            }

            let where_ = &reachable[pusher];
            if matches!(where_, Reach::None) {
                continue;
            }

            // Items that may stand anywhere they fit, pushing with the strongest
            // fish's power, differ only in their shape - so one of each shape
            // answers for all of them (docs/021).
            if matches!(where_, Reach::Anywhere) && !level.models[pusher].is_alive {
                let class = tables.shape_class(pusher);
                if tried[class] {
                    continue;
                }

                tried[class] = true;
            }

            // A fish pushing directly is held to its own strength; an item doing
            // the pushing has whatever fish drives the chain behind it.
            let def = &level.models[pusher];
            let power = if def.is_alive { def.power } else { strongest };
            if power >= heaviest
                && pusher_lands_on(
                    level,
                    room,
                    solid,
                    where_,
                    pusher,
                    model,
                    dx,
                    dy,
                    tables.face(pusher, d),
                    tables.face(model, d ^ 1),
                )
            {
                return true;
            }
        }
    }

    false
}

/// Where each model that might move could be standing when it does the
/// shoving. A fish swims, so plain connectivity from where it is; an item only
/// goes where it is pushed, so "every placement that fits".
fn pusher_reachability(
    level: &Level,
    room: &Room,
    solid: &[bool],
    mobile: &[bool],
    gone: &[bool],
    fish_anywhere: bool,
) -> Vec<Reach> {
    let count = level.model_count();
    let mut reachable: Vec<Reach> = (0..count).map(|_| Reach::None).collect();

    if !fish_anywhere {
        for unit in level.units.iter() {
            if mobile[unit.model] {
                reachable[unit.model] = Reach::Cells(swim_reach(level, room, solid, unit.model));
            }
        }
    }

    for i in 0..count {
        if !mobile[i] || gone[i] || !matches!(reachable[i], Reach::None) {
            continue;
        }

        reachable[i] = Reach::Anywhere;
    }

    reachable
}

/// Anchors this fish can swim to from where it is.
fn swim_reach(level: &Level, room: &Room, solid: &[bool], model: usize) -> Vec<bool> {
    let w = level.width;
    let mut seen = vec![false; (w * level.height) as usize];
    let at = room.state(model);
    let (ax, ay) = (at.x as i32, at.y as i32);

    if at.is_out || !StuckAnalysis::fits(level, model, solid, ax, ay) {
        return seen;
    }

    let mut queue = VecDeque::new();
    seen[(ay * w + ax) as usize] = true;
    queue.push_back(ay * w + ax);
    flood(level, model, solid, &mut seen, &mut queue);
    seen
}

fn strongest_fish(level: &Level, room: &Room) -> Weight {
    let mut strongest = Weight::None;
    for unit in level.units.iter() {
        let s = room.state(unit.model);
        if s.is_alive && !s.is_out && level.models[unit.model].power > strongest {
            strongest = level.models[unit.model].power;
        }
    }

    strongest
}

/// Whether the pusher can stand where a step in (dx, dy) lands its shape on the
/// model. `pusher_front`: the pusher's marks with no mark of its own one step
/// ahead; `target_back`: the target's marks with no mark of its own one step behind.
fn pusher_lands_on(
    level: &Level,
    room: &Room,
    solid: &[bool],
    reachable: &Reach,
    pusher: usize,
    model: usize,
    dx: i32,
    dy: i32,
    pusher_front: &[usize],
    target_back: &[usize],
) -> bool {
    let (w, h) = (level.width, level.height);
    let pusher_shape = &level.models[pusher].shape;
    let target_shape = &level.models[model].shape;
    let target = room.state(model);

    // Solve for the anchor directly: only the pusher's front face can make the
    // contact, and only on the target's back face.
    for &t in target_back {
        let tx = target.x as i32 + target_shape.mark_x[t] as i32;
        let ty = target.y as i32 + target_shape.mark_y[t] as i32;
        for &m in pusher_front {
            let ax = tx - dx - pusher_shape.mark_x[m] as i32;
            let ay = ty - dy - pusher_shape.mark_y[m] as i32;
            if (ax as u32) < w as u32 && (ay as u32) < h as u32 {
                let ok = match reachable {
                    Reach::Anywhere => StuckAnalysis::fits(level, pusher, solid, ax, ay),
                    Reach::Cells(cells) => cells[(ay * w + ax) as usize],
                    Reach::None => false,
                };
                if ok {
                    return true;
                }
            }
        }
    }

    false
}

/// Whether a push in this direction could actually shift the model - a static
/// reading of `Rules::canMoveOthers()`. A push propagates through a chain, and
/// succeeds as long as the far end has somewhere to go and the fish is strong
/// enough for everything in it. `visited` is the chain so far (indexed by
/// model; C# `HashSet<int>`), `heaviest` the heaviest model in it.
fn can_shift_chain(
    level: &Level,
    room: &Room,
    type_immovable: &[bool],
    mobile: &[bool],
    gone: &[bool],
    model: usize,
    dx: i32,
    dy: i32,
    visited: &mut [bool],
    heaviest: &mut Weight,
) -> bool {
    if visited[model] {
        return true; // already accounted for in this chain
    }

    visited[model] = true;

    let def = &level.models[model];
    let at = room.state(model);
    if def.weight > *heaviest {
        *heaviest = def.weight;
    }

    let count = level.model_count();
    for m in 0..def.shape.mark_x.len() {
        let cx = at.x as i32 + def.shape.mark_x[m] as i32 + dx;
        let cy = at.y as i32 + def.shape.mark_y[m] as i32 + dy;

        if (cx as u32) >= level.width as u32 || (cy as u32) >= level.height as u32 {
            // Off the edge is the border: passable only for something whose goal
            // is to leave, solid for everything else.
            if matches!(def.goal, GoalKind::Out | GoalKind::Escape) {
                continue;
            }

            return false;
        }

        let other = room.get_model(cx, cy);
        if other == Room::EMPTY || other as usize == model || other as usize >= count || gone[other as usize] {
            continue;
        }

        let other = other as usize;
        if type_immovable[other] {
            return false; // the chain runs into the room itself
        }

        if mobile[other] {
            // Something already known to move might have moved away by then.
            continue;
        }

        if !can_shift_chain(level, room, type_immovable, mobile, gone, other, dx, dy, visited, heaviest) {
            return false;
        }
    }

    true
}

/// Distinct models occupying the cells this model's shape would cover one step away.
fn neighbours(level: &Level, room: &Room, model: usize, dx: i32, dy: i32) -> Vec<usize> {
    let mut found = Vec::new();
    let def = &level.models[model];
    let at = room.state(model);
    let count = level.model_count();

    for m in 0..def.shape.mark_x.len() {
        let cx = at.x as i32 + def.shape.mark_x[m] as i32 + dx;
        let cy = at.y as i32 + def.shape.mark_y[m] as i32 + dy;
        let other = room.get_model(cx, cy);
        if other != Room::EMPTY
            && other as usize != model
            && (other as usize) < count
            && !found.contains(&(other as usize))
        {
            found.push(other as usize);
        }
    }

    found
}
