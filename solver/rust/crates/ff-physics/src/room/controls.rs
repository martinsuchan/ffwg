//! Port of `Room.Controls.cs`: turning a move symbol into a move. Port of
//! legacy/src/level/Unit.cpp's driveOrder/goLeft/goRight/goUp/goDown plus the
//! one entry point of Controls.cpp the solver needs, makeMove()
//! (web/src/game/{Unit,Controls}.ts).
//!
//! Everything about *interactive* control is gone: held/queued keys, the
//! shared arrow keys, which fish is "active", mouse pathfinding. A symbol names
//! both the fish and the direction on its own, which is exactly why a search
//! never has to model an active fish - and why a solution is a plain string
//! that the browser port can replay unchanged (docs/021).

use super::Room;
use crate::enums::Dir;
use crate::model_state::UnitDef;

impl Room {
    /// Drives whichever unit owns `symbol`, regardless of which fish a player
    /// would have had selected. Port of Controls::makeMove(). Returns whether a
    /// unit moved or turned.
    pub(crate) fn make_move(&mut self, symbol: char) -> bool {
        for u in 0..self.level.units.len() {
            let unit = self.level.units[u];
            if self.drive_order(&unit, symbol) {
                self.step_count += 1;
                return true;
            }
        }

        false
    }

    /// Applies `symbol` if it belongs to this unit. Port of Unit::driveOrder().
    ///
    /// Gated on will_move (alive and not out), NOT on the interactive
    /// canDrive() - i.e. it ignores `busy`. A recorded symbol is an
    /// already-decided move that provably happened; re-checking `busy` desyncs
    /// windoze's replay, whose live Lua toggles it a round off from when the
    /// string was recorded (docs/035).
    fn drive_order(&mut self, unit: &UnitDef, symbol: char) -> bool {
        if !self.will_move(unit.model) {
            return false;
        }

        if symbol == unit.left {
            return self.go_left(unit.model);
        }
        if symbol == unit.right {
            return self.go_right(unit.model);
        }
        if symbol == unit.up {
            return self.action_move_dir(unit.model, Dir::Up);
        }
        if symbol == unit.down {
            return self.action_move_dir(unit.model, Dir::Down);
        }
        false
    }

    /// This unit can still move at some point - alive and not yet out (Unit::willMove()).
    #[inline(always)]
    pub(crate) fn will_move(&self, model: usize) -> bool {
        let m = &self.models[model];
        m.is_alive && !m.is_lost
    }

    /// Facing left is required before a left move actually happens - facing
    /// right first just turns you around, and that turn costs a move symbol of
    /// its own (Unit::goLeft()). The same symbol records both, so replaying a
    /// string against the same starting facing reproduces the turn/move split
    /// with no separate marker (docs/021) - which is also why facing has to be
    /// part of a search state.
    fn go_left(&mut self, model: usize) -> bool {
        if self.models[model].is_left {
            return self.action_move_dir(model, Dir::Left);
        }

        self.action_turn_side(model);
        true
    }

    fn go_right(&mut self, model: usize) -> bool {
        if !self.models[model].is_left {
            return self.action_move_dir(model, Dir::Right);
        }

        self.action_turn_side(model);
        true
    }

    /// Every move symbol this level accepts, for a search's successor
    /// generation: per unit (model order) up, down, left, right. Writes them to
    /// `destination` (at least [`Room::move_symbol_count`] long) and returns how
    /// many were written.
    pub fn get_move_symbols(&self, destination: &mut [char]) -> usize {
        let mut count = 0;
        for unit in self.level.units.iter() {
            destination[count] = unit.up;
            destination[count + 1] = unit.down;
            destination[count + 2] = unit.left;
            destination[count + 3] = unit.right;
            count += 4;
        }

        count
    }

    /// Upper bound for [`Room::get_move_symbols`]'s buffer.
    pub fn move_symbol_count(&self) -> usize {
        self.level.units.len() * 4
    }
}
