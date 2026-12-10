//! Port of `Room.FastPath.cs`: a shortcut through apply_move for the moves that
//! cannot change anything but the fish making them: turning round, and swimming
//! into open water from under nothing. Measured over a solver-style
//! exploration, those are 70-75% of all move attempts and 80-89% of the time
//! apply_move spends (review P2) - each one running a full round: four passes
//! over every model, death checks, the fall fixpoint and the border walk, to
//! conclude that nothing happened.
//!
//! Why a round after such a move is provably empty, given a fresh room (the
//! last round found nothing to fall and nobody to leave, on this very
//! configuration) and no corpse counting down:
//!
//!  - Turn: nothing moves. Deaths, falls and exits are functions of the
//!    configuration, which is the one the last round already checked.
//!  - Inert step: the destination cells are empty, so nothing is pushed; no
//!    movable model rests on the fish's cells, so nothing loses support;
//!    arriving under a settled stack cannot crush (the stack was already held
//!    by a wall or a strong enough fish, and still is); nothing else was pushed
//!    this round, so check_dead_move has nothing to fire on. The one thing that
//!    can change is who may leave the room: the fish itself at its new place,
//!    or another goal model whose way out it was blocking - both only ever true
//!    for a model touching an edge, so any such model sends the move down the
//!    full path instead.
//!
//! What the shortcut does not reproduce: TouchDir is not cleared on every
//! model, as a real round's occupy_new_pos would. It is write-only for the
//! physics (only level Lua reads it, which the solver has none of) and excluded
//! from the state key and the physics fingerprint for exactly this reason.
//! Everything else - every other field of every model, the step count,
//! freshness - is identical, which the physics digest test checks over random
//! walks on every level.

use super::Room;
use crate::enums::{Action, Dir, Weight};

impl Room {
    pub(crate) fn init_fast_path(&mut self) {
        let n = self.level.models.len();
        let mut min_x = vec![0i8; n];
        let mut min_y = vec![0i8; n];
        let mut max_x = vec![0i8; n];
        let mut max_y = vec![0i8; n];
        let mut goals = Vec::new();

        for i in 0..n {
            let shape = &self.level.models[i].shape;
            let (mut lo_x, mut lo_y, mut hi_x, mut hi_y) = (i8::MAX, i8::MAX, i8::MIN, i8::MIN);
            for m in 0..shape.mark_count() {
                lo_x = lo_x.min(shape.mark_x[m]);
                lo_y = lo_y.min(shape.mark_y[m]);
                hi_x = hi_x.max(shape.mark_x[m]);
                hi_y = hi_y.max(shape.mark_y[m]);
            }

            (min_x[i], min_y[i], max_x[i], max_y[i]) = (lo_x, lo_y, hi_x, hi_y);
            if i < self.model_count() && self.should_go_out(i) {
                goals.push(i);
            }
        }

        self.min_mark_x = min_x.into_boxed_slice();
        self.min_mark_y = min_y.into_boxed_slice();
        self.max_mark_x = max_x.into_boxed_slice();
        self.max_mark_y = max_y.into_boxed_slice();
        self.goal_models = goals.into_boxed_slice();
    }

    /// Applies `symbol` without simulating a round when that provably changes
    /// nothing else. `None` means "not handled here" - the caller runs the full
    /// path, which also decides whether the move is legal at all. `Some(turn)`:
    /// applied, and whether it was a turn on the spot (C# `out bool turn`).
    pub(crate) fn try_fast_move(&mut self, symbol: char) -> Option<bool> {
        if self.last_action != Action::No {
            return None;
        }

        for u in 0..self.level.units.len() {
            let unit = self.level.units[u];
            let dir = if symbol == unit.left {
                Dir::Left
            } else if symbol == unit.right {
                Dir::Right
            } else if symbol == unit.up {
                Dir::Up
            } else if symbol == unit.down {
                Dir::Down
            } else {
                Dir::No
            };
            if dir == Dir::No {
                continue;
            }

            let model = unit.model;
            let m = &self.models[model];
            if !m.is_alive || m.is_lost || self.has_pending_corpse() {
                return None;
            }

            let is_left = m.is_left;
            if (dir == Dir::Left && !is_left) || (dir == Dir::Right && is_left) {
                self.models[model].is_left = !is_left; // Unit::goLeft/goRight against your facing: a turn
                self.finish_fast_move();
                return Some(true);
            }

            if !self.is_inert_step(model, dir) {
                return None;
            }

            self.unmask(model);
            let m = &mut self.models[model];
            m.x = m.x.wrapping_add(dir.x() as i16);
            m.y = m.y.wrapping_add(dir.y() as i16);
            self.mask(model);
            self.finish_fast_move();
            return Some(false);
        }

        None
    }

    #[inline(always)]
    fn finish_fast_move(&mut self) {
        self.step_count += 1;
        self.last_action = Action::No;
        self.last_impact = Weight::None;
        self.last_dead_count = 0;
    }

    /// A dead fish not yet removed: rounds tick its removal countdown, so none may be skipped.
    fn has_pending_corpse(&self) -> bool {
        for unit in self.level.units.iter() {
            let m = &self.models[unit.model];
            if !m.is_alive && !m.is_lost {
                return true;
            }
        }

        false
    }

    fn is_inert_step(&self, model: usize, dir: Dir) -> bool {
        let shape = &self.level.models[model].shape;
        let (x, y) = (self.models[model].x as i32, self.models[model].y as i32);
        let (dx, dy) = (dir.x(), dir.y());
        let (width, height) = (self.width, self.height);

        for k in 0..shape.mark_count() {
            // Into open water only: anything else is a push or a refusal.
            let nx = x + shape.mark_x[k] as i32 + dx;
            let ny = y + shape.mark_y[k] as i32 + dy;
            if (nx as u32) >= (width as u32) || (ny as u32) >= (height as u32) {
                return false;
            }

            let there = self.field[(ny * width + nx) as usize] as i32;
            if there != Room::EMPTY && there != model as i32 {
                return false;
            }

            // Holding nothing up: whatever sits on the fish must be wall.
            let ax = x + shape.mark_x[k] as i32;
            let ay = y + shape.mark_y[k] as i32 - 1;
            if (ax as u32) < (width as u32) && (ay as u32) < (height as u32) {
                let above = self.field[(ay * width + ax) as usize] as i32;
                if above != Room::EMPTY && above != model as i32 && !self.is_wall(above as usize) {
                    return false;
                }
            }
        }

        // Nobody's way out may change: not the fish's at its new place, and not
        // that of another goal model it might have been blocking.
        for &goal in self.goal_models.iter() {
            let g = &self.models[goal];
            if g.is_lost {
                continue;
            }

            let gx = g.x as i32 + if goal == model { dx } else { 0 };
            let gy = g.y as i32 + if goal == model { dy } else { 0 };
            if gx + self.min_mark_x[goal] as i32 <= 0
                || gy + self.min_mark_y[goal] as i32 <= 0
                || gx + self.max_mark_x[goal] as i32 >= width - 1
                || gy + self.max_mark_y[goal] as i32 >= height - 1
            {
                return false;
            }
        }

        true
    }
}
