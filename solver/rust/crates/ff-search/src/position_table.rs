//! The places a mobile model can ever occupy (solver/docs/047), for the
//! compact key: a position is stored as its index in this list instead of as
//! a cell of the whole room.
//!
//! The list must hold every place a search can reach, whatever the other
//! mobile models do, or the codec panics. It is a flood fill over anchor
//! positions from where the model stands after the load-time settle:
//!
//! - **fits**: every mark inside the room lies on a cell no static model holds
//!   (static: every model outside the key's model set, which never moves);
//!   marks outside the room only for a model that leaves it (goal Out or
//!   Escape);
//! - **pushed** (models that neither swim nor leave): a step down is always
//!   possible (a fall, or a push from above); a step sideways or up only with
//!   a pusher behind it, so some mark whose neighbour on the trailing side is
//!   not a mark must have that neighbour on a cell a mobile model can hold
//!   (not static, or outside the room). A push only ever moves a model from a
//!   pusher that occupies such a cell (`Room::get_resist`: the pushed model
//!   holds a cell of the pusher's shape moved one step), a fish from its own
//!   cells, an item of the pushed chain from its cells; a fall moves only down;
//!   nothing moves an item any other way.
//!
//! Interchangeable items (`ItemSymmetry`) share one list, the union over the
//! class: the canonical key may hand any member's position to any other.

use std::sync::Arc;

use ff_physics::{GoalKind, Level, Room};

use crate::item_symmetry::ItemSymmetry;

/// One model's (or class's) places, as indices into its anchor box: the room
/// grown by the shape plus one cell on every side (the old codec's range).
#[derive(Debug)]
pub struct PositionTable {
    pub x_min: i32,
    pub y_min: i32,
    pub columns: i32,
    pub rows: i32,
    /// Per box cell (`dy * columns + dx`): the place's index + 1, or 0.
    pub code_of: Box<[u16]>,
    /// Per index: the anchor (x, y).
    pub place: Box<[(i16, i16)]>,
}

impl PositionTable {
    pub fn count(&self) -> usize {
        self.place.len()
    }
}

/// The table of every model of `models` (indexed like it), against the
/// static cells of the key's model set `mobile` (a superset of `models`).
pub fn position_tables(level: &Level, models: &[usize], mobile: &[usize]) -> Vec<Arc<PositionTable>> {
    let room = Room::new(Arc::new(level.clone())).expect("a level that loads");
    let (width, height) = (level.width, level.height);
    let field = room.field();
    let mut is_mobile = vec![false; level.models.len()];
    for &m in mobile {
        is_mobile[m] = true;
    }

    let is_static = |x: i32, y: i32| -> bool {
        if x < 0 || y < 0 || x >= width || y >= height {
            return false;
        }

        let v = field[(y * width + x) as usize];
        v >= 0 && !is_mobile[v as usize]
    };

    let classes = ItemSymmetry::classes(level, models);
    let mut seeds: Vec<Vec<usize>> = (0..models.len()).map(|n| vec![n]).collect();
    for class in &classes {
        for &n in class {
            seeds[n] = class.clone();
        }
    }

    let mut tables: Vec<Option<Arc<PositionTable>>> = vec![None; models.len()];
    for n in 0..models.len() {
        if tables[n].is_some() {
            continue;
        }

        let model = models[n];
        let def = &level.models[model];
        let shape = &def.shape;
        let leaves = matches!(def.goal, GoalKind::Out | GoalKind::Escape);
        let free_moving = def.is_alive || leaves;
        let x_min = -shape.w - 1;
        let y_min = -shape.h - 1;
        let columns = width + shape.w + 3;
        let rows = height + shape.h + 3;
        let marks: Vec<(i32, i32)> =
            (0..shape.mark_count()).map(|i| (shape.mark_x[i] as i32, shape.mark_y[i] as i32)).collect();

        let fits = |x: i32, y: i32| -> bool {
            marks.iter().all(|&(mx, my)| {
                let (cx, cy) = (x + mx, y + my);
                let inside = cx >= 0 && cy >= 0 && cx < width && cy < height;
                if inside { !is_static(cx, cy) } else { leaves }
            })
        };
        // Some trailing-side neighbour a pusher can hold, for a step (dx, dy).
        let pushable = |x: i32, y: i32, dx: i32, dy: i32| -> bool {
            marks.iter().any(|&(mx, my)| !marks.contains(&(mx - dx, my - dy)) && !is_static(x + mx - dx, y + my - dy))
        };

        let cells = (columns * rows) as usize;
        let mut seen = vec![false; cells];
        let mut stack: Vec<(i32, i32)> = Vec::new();
        for &s in &seeds[n] {
            let st = room.state(models[s]);
            if !st.is_lost {
                stack.push((st.x as i32, st.y as i32));
            }
        }

        while let Some((x, y)) = stack.pop() {
            let (bx, by) = (x - x_min, y - y_min);
            if bx < 0 || by < 0 || bx >= columns || by >= rows {
                continue;
            }

            let i = (by * columns + bx) as usize;
            if seen[i] {
                continue;
            }

            seen[i] = true;
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if fits(nx, ny) && (free_moving || dy == 1 || pushable(x, y, dx, dy)) {
                    stack.push((nx, ny));
                }
            }
        }

        let mut code_of = vec![0u16; cells].into_boxed_slice();
        let mut place = Vec::new();
        for (i, &s) in seen.iter().enumerate() {
            if s {
                place.push(((i as i32 % columns + x_min) as i16, (i as i32 / columns + y_min) as i16));
                assert!(place.len() < u16::MAX as usize, "{}: too many places for one model", level.name);
                code_of[i] = place.len() as u16;
            }
        }

        let table = Arc::new(PositionTable { x_min, y_min, columns, rows, code_of, place: place.into_boxed_slice() });
        for &s in &seeds[n] {
            tables[s] = Some(Arc::clone(&table));
        }
    }

    tables.into_iter().map(|t| t.expect("every slot has a table")).collect()
}
