//! Port of `Room.Rules.cs`: movement, pushing, falling and death rules for one
//! model. Port of legacy/src/level/Rules.h/.cpp (web/src/game/Rules.ts); see
//! docs/007 for the plain-English writeup of what each check means.
//!
//! Every method takes the model index the original would have called on
//! `this`, so the structure stays readable side by side with Rules.cpp.
//!
//! Intentionally dropped: save/undo (change_setLocation), the "strict_rules"
//! option (this always uses the strict, default branch of checkDeadMove), and
//! the visual move-streak. touchDir and touchSpec ARE ported - touchSpec is
//! load-bearing for windoze's output plug.
//!
//! Every resist frame is closed on every exit path, after any frame opened
//! inside its loop (the C# `using` scopes), in the same order.

use super::{DEATH_REMOVE_ROUNDS, Room};
use crate::enums::{Action, Dir, Weight};

/// The tri-state "is this model, directly or through a stack, resting on X"
/// tests. Port of legacy/src/level/{OnStack,OnWall,OnStrongPad}.h
/// (web/src/game/OnCondition.ts), as an enum rather than a trait so the
/// recursion carries no allocation and no dynamic dispatch.
#[doc(hidden)]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnCond {
    /// OnStack: an inert, settled object that is itself safely supported.
    /// Unreachable, like the original's OnStack.h - legacy Rules exposes
    /// isOnStack() but nothing ever calls it. Kept so the condition set matches
    /// the game's.
    Stack,

    /// OnWall: the wall (or the border) itself.
    Wall,

    /// OnStrongPad(weight): the wall, or a fish strong enough to hold `weight`.
    StrongPad,
}

impl Room {
    /// Applies the move decided last round (Rules::freeOldPos() and
    /// Rules::occupyNewPos() in one: see [`Room::step_masked`]).
    pub(crate) fn occupy_new_pos(&mut self, model: usize) {
        let m = &mut self.models[model];
        m.touch_dir = Dir::No;
        let dir = m.dir;
        if dir != Dir::No {
            m.pushing = false;
            self.step_masked(model, dir);
        }
    }

    pub(crate) fn check_dead(&mut self, model: usize, last_action: Action) -> bool {
        let mut dead = false;
        if self.models[model].is_alive {
            dead = match last_action {
                Action::Fall => self.check_dead_fall(model),
                Action::Move => self.check_dead_move(model),
                Action::No => false,
            };

            if !dead {
                dead = self.check_dead_stress(model);
            }

            if dead {
                self.models[model].ready_to_die = true;
            }
        }

        dead
    }

    /// Crushed by an object that was just pushed squarely onto your back.
    pub(crate) fn check_dead_move(&mut self, model: usize) -> bool {
        let resist = self.get_resist(model, Dir::Up);
        let end = self.arena.top();
        for i in resist.start..end {
            let r = self.arena.at(i);
            if !self.models[r].is_alive {
                let resist_dir = self.models[r].dir;
                if resist_dir != Dir::No && resist_dir != Dir::Up && self.is_on_holder_backs(r) {
                    self.arena.close(resist);
                    return true;
                }
            }
        }

        self.arena.close(resist);
        false
    }

    /// Something actively falling lands on you with no wall in its support chain.
    pub(crate) fn check_dead_fall(&mut self, model: usize) -> bool {
        self.collect_who_is_falling(model);
        for i in 0..self.falling.count() {
            let k = self.falling.at(i);
            if !self.is_on_wall(k) {
                return true;
            }
        }

        false
    }

    /// Something too heavy for your power rests on you with no other adequate support.
    pub(crate) fn check_dead_stress(&mut self, model: usize) -> bool {
        self.collect_who_is_heavier(model, self.power(model));
        for i in 0..self.heavier.count() {
            let k = self.heavier.at(i);
            if !self.is_on_strong_pad(k, self.models[k].weight) {
                return true;
            }
        }

        false
    }

    pub(crate) fn change_state(&mut self, model: usize) {
        let m = &mut self.models[model];
        m.dir = Dir::No;

        if m.ready_to_turn {
            m.ready_to_turn = false;
            m.is_left = !m.is_left;
        }

        m.ready_to_active = false;

        if m.ready_to_die {
            m.ready_to_die = false;
            self.change_die(model);
            self.models[model].death_rounds_left = DEATH_REMOVE_ROUNDS;
        } else if !m.is_lost && m.death_rounds_left > 0 {
            m.death_rounds_left -= 1;
            if m.death_rounds_left == 0 {
                self.unmask(model);
                self.change_remove(model);
            }
        }
    }

    /// Lets a goal_escape/goal_out model walk toward and through the border
    /// (Rules::actionOut()). Note this is automatic: once a fish stands at the
    /// edge with a clear way out it leaves without being driven, which is why
    /// escaping never costs a move symbol.
    ///
    /// Returns the out-depth: 0 not going out, -1 just vanished.
    pub(crate) fn action_out(&mut self, model: usize) -> i16 {
        let m = &self.models[model];
        if !m.is_lost && !m.busy && m.dir == Dir::No && self.should_go_out(model) {
            if self.is_fully_out(model) {
                self.change_go_out(model);
                self.models[model].out_depth = -1;
            } else {
                let border_dir = self.get_border_dir(model);
                if border_dir != Dir::No {
                    self.change_going_out(model);
                    self.move_dir_brute(model, border_dir);
                    let m = &mut self.models[model];
                    m.out_depth = m.out_depth.wrapping_add(1);
                } else {
                    self.models[model].out_depth = 0;
                }
            }
        }

        self.models[model].out_depth
    }

    pub(crate) fn action_fall(&mut self, model: usize) {
        let m = &mut self.models[model];
        m.dir = Dir::Down;
        m.last_fall = true;
    }

    pub(crate) fn clear_last_fall(&mut self, model: usize) -> bool {
        let m = &mut self.models[model];
        let last = m.last_fall;
        m.last_fall = false;
        last
    }

    // -------------------------------------------------- support queries --

    pub(crate) fn is_on_cond(&mut self, model: usize, cond: OnCond, pad_weight: Weight) -> bool {
        if self.cond_satisfy(model, cond, pad_weight) {
            return true;
        }
        if self.cond_wrong(model, cond, pad_weight) {
            return false;
        }

        self.hide(model);
        let mut result = false;
        let resist = self.get_resist(model, Dir::Down);
        let end = self.arena.top();
        for i in resist.start..end {
            let r = self.arena.at(i);
            if self.is_on_cond(r, cond, pad_weight) {
                result = true;
                break;
            }
        }

        self.arena.close(resist);
        self.unhide(model);
        result
    }

    fn cond_satisfy(&mut self, model: usize, cond: OnCond, pad_weight: Weight) -> bool {
        match cond {
            OnCond::Stack => {
                let m = &self.models[model];
                !m.is_alive && m.dir == Dir::No && self.is_on_strong_pad(model, Weight::Light)
            }
            OnCond::Wall => self.is_wall(model),
            OnCond::StrongPad => {
                self.is_wall(model) || (self.models[model].is_alive && self.power(model) >= pad_weight)
            }
        }
    }

    fn cond_wrong(&self, model: usize, cond: OnCond, pad_weight: Weight) -> bool {
        let m = &self.models[model];
        match cond {
            OnCond::Stack => m.is_alive,
            OnCond::Wall => m.is_alive,
            OnCond::StrongPad => m.is_alive && self.power(model) < pad_weight,
        }
    }

    pub(crate) fn is_on_wall(&mut self, model: usize) -> bool {
        self.is_on_cond(model, OnCond::Wall, Weight::None)
    }

    pub(crate) fn is_on_strong_pad(&mut self, model: usize, weight: Weight) -> bool {
        self.is_on_cond(model, OnCond::StrongPad, weight)
    }

    /// Every alive model directly under us fully accounts for all our (possibly
    /// indirect) support (Rules::isOnHolderBacks()).
    pub(crate) fn is_on_holder_backs(&mut self, model: usize) -> bool {
        let mut num_direct_holders = 0usize;
        let resist = self.get_resist(model, Dir::Down);
        let end = self.arena.top();
        for i in resist.start..end {
            let r = self.arena.at(i);
            if self.models[r].is_alive {
                num_direct_holders += 1;
            }
        }

        self.arena.close(resist);

        self.collect_pads(model);
        num_direct_holders == self.pads.count()
    }

    /// All alive fish and walls (transitively) supporting us from below (Rules::getPads()).
    pub(crate) fn collect_pads(&mut self, model: usize) {
        self.pads.reset();
        self.collect_pads_into(model);
    }

    fn collect_pads_into(&mut self, model: usize) {
        self.hide(model);
        let resist = self.get_resist(model, Dir::Down);
        let end = self.arena.top();
        for i in resist.start..end {
            let r = self.arena.at(i);
            if self.models[r].is_alive || self.is_wall(r) {
                self.pads.add(r);
            } else {
                self.collect_pads_into(r);
            }
        }

        self.arena.close(resist);
        self.unhide(model);
    }

    #[inline(always)]
    fn is_falling(&self, model: usize) -> bool {
        !self.models[model].is_alive && self.models[model].dir == Dir::Down
    }

    /// Actively-falling objects above us, through a stack of inert items (Rules::whoIsFalling()).
    pub(crate) fn collect_who_is_falling(&mut self, model: usize) {
        self.falling.reset();
        self.collect_who_is_falling_into(model);
    }

    fn collect_who_is_falling_into(&mut self, model: usize) {
        self.hide(model);
        let resist = self.get_resist(model, Dir::Up);
        let end = self.arena.top();
        for i in resist.start..end {
            let r = self.arena.at(i);
            if !self.is_wall(r) && !self.models[r].is_alive {
                if self.is_falling(r) {
                    self.falling.add(r);
                } else {
                    self.collect_who_is_falling_into(r);
                }
            }
        }

        self.arena.close(resist);
        self.unhide(model);
    }

    #[inline(always)]
    fn is_heavier(&self, model: usize, power: Weight) -> bool {
        let m = &self.models[model];
        !self.is_wall(model) && !m.is_alive && m.weight > power
    }

    /// Objects above us (transitively) too heavy for `power` to hold (Rules::whoIsHeavier()).
    pub(crate) fn collect_who_is_heavier(&mut self, model: usize, power: Weight) {
        self.heavier.reset();
        self.collect_who_is_heavier_into(model, power);
    }

    fn collect_who_is_heavier_into(&mut self, model: usize, power: Weight) {
        self.hide(model);
        let resist = self.get_resist(model, Dir::Up);
        let end = self.arena.top();
        for i in resist.start..end {
            let r = self.arena.at(i);
            if !self.is_wall(r) {
                if self.is_heavier(r, power) {
                    self.heavier.add(r);
                } else {
                    self.collect_who_is_heavier_into(r, power);
                }
            }
        }

        self.arena.close(resist);
        self.unhide(model);
    }

    // ---------------------------------------------------------- pushing --

    /// Everything resisting us in `dir` would retreat before a push of `power` (Rules::canMoveOthers()).
    pub(crate) fn can_move_others(&mut self, model: usize, dir: Dir, power: Weight) -> bool {
        let mut result = true;
        self.hide(model);
        let resist = self.get_resist(model, dir);
        let end = self.arena.top();
        let should_go_out = self.should_go_out(model);
        for i in resist.start..end {
            let r = self.arena.at(i);
            // A model on its way out is allowed to push "into" the border.
            if should_go_out && self.is_border(r) {
                continue;
            }

            if !self.can_dir(r, dir, power) {
                result = false;
                break;
            }
        }

        self.arena.close(resist);
        self.unhide(model);
        result
    }

    /// Whether others pushing with `power` can move us. Alive models can never be pushed (Rules::canDir()).
    fn can_dir(&mut self, model: usize, dir: Dir, power: Weight) -> bool {
        let m = &self.models[model];
        if !m.is_alive && power >= m.weight {
            if self.is_wall(model) && !self.should_go_out(model) {
                return false;
            }

            return self.can_move_others(model, dir, power);
        }

        false
    }

    /// Commits the move for us and everything we push (Rules::moveDirBrute()).
    pub(crate) fn move_dir_brute(&mut self, model: usize, dir: Dir) {
        self.hide(model);
        let resist = self.get_resist(model, dir);
        let end = self.arena.top();
        for i in resist.start..end {
            let r = self.arena.at(i);
            if !self.is_border(r) {
                self.move_dir_brute(r, dir);
                self.models[model].pushing = true;
            }
        }

        self.arena.close(resist);
        self.models[model].dir = dir;
        self.unhide(model);
    }

    /// Tries to move. Only sets [`crate::ModelState::dir`] - the position is
    /// committed by occupy_new_pos next round (docs/007). Either everything
    /// resisting retreats, or nothing moves at all.
    pub(crate) fn action_move_dir(&mut self, model: usize, dir: Dir) -> bool {
        if self.can_move_others(model, dir, self.power(model)) {
            self.move_dir_brute(model, dir);
            return true;
        }

        // Blocked. Two special cases before recording a plain touch, matching
        // Rules::actionMoveDir's canMoveOthers -> touchSpec -> setTouched.
        // Without a plug in the level no model's out_dir is ever set, so
        // touch_spec cannot fire and is skipped.
        if self.has_plugs && self.touch_spec(model, dir) {
            return true;
        }

        if self.record_touches {
            self.set_touched(model, dir);
        }

        false
    }

    /// A fish blocked by exactly one "output_DIR" plug that opens the way it is
    /// pushing goes out through it (Rules::touchSpec()). windoze's spuntik only:
    /// the guard is "resisted by that plug and nothing else", so no other level
    /// can reach it.
    fn touch_spec(&mut self, model: usize, dir: Dir) -> bool {
        let resist = self.get_resist(model, dir);
        let items = self.arena.items(resist);
        if items.len() != 1 || self.models[items[0]].out_dir != dir {
            self.arena.close(resist);
            return false;
        }

        let plug = items[0];
        self.arena.close(resist);

        self.dec_out_capacity(plug);
        self.unmask(model);
        self.change_go_out(model);
        true
    }

    /// Clears every model's TouchDir, as the next round's OccupyNewPos would. For a
    /// caller that probes a blocked push and then asks what it touched (the window
    /// optimiser's atomic block, which mirrors windoze's code.lua). No physics
    /// reads TouchDir.
    pub fn clear_touches(&mut self) {
        for m in self.models.iter_mut() {
            m.touch_dir = Dir::No;
        }
    }

    /// Records which way this model - and everything dead it is pushing against -
    /// pushed without being able to move (Rules::setTouched()). Write-only as far
    /// as physics is concerned; a level's code.lua reads it via getTouchDir()
    /// (docs/033), so it is ported to keep state identical, not because the
    /// solver needs it.
    fn set_touched(&mut self, model: usize, dir: Dir) {
        self.models[model].touch_dir = dir;
        if !self.is_wall(model) {
            self.hide(model);
            let resist = self.get_resist(model, dir);
            let end = self.arena.top();
            for i in resist.start..end {
                let r = self.arena.at(i);
                if !self.models[r].is_alive {
                    self.set_touched(r, dir);
                }
            }

            self.arena.close(resist);
            self.unhide(model);
        }
    }

    pub(crate) fn action_turn_side(&mut self, model: usize) {
        self.models[model].ready_to_turn = true;
    }

    /// Rules::isAtBorder() - sits against the room's edge with a clear way out.
    pub fn is_at_border(&mut self, model: usize) -> bool {
        self.get_border_dir(model) != Dir::No
    }
}
