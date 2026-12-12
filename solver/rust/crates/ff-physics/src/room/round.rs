//! Port of `Room.Round.cs`: the round pipeline. Port of legacy/src/level/
//! Room.cpp's nextRound/beginFall/prepareRound/fallout/falldown/loadMove
//! (web/src/game/Room.ts), minus everything that needs a player or a screen.
//!
//! The engine's decide-this-round / apply-next-round split (docs/007) is kept
//! exactly: a move only sets Rules.dir, and the position is committed by the
//! NEXT round's prepare_round(). What that means for a search is spelled out on
//! [`Room::apply_move`].

use super::{MAX_SETTLE_ROUNDS, Room};
use crate::enums::{Action, Weight};
use crate::error::{Error, Result};

impl Room {
    /// Settles pending falls, checks who died, then lets escaping models step
    /// toward the border or unsupported items fall one cell. Port of
    /// Room::beginFall().
    fn begin_fall(&mut self) {
        self.prepare_round();
        self.last_action = Action::No;
        // Reset every round, so a round where nothing falls (or where fallout()
        // pre-empts falldown() entirely) reports "no impact" rather than a stale
        // value from an earlier round.
        self.last_impact = Weight::None;

        if self.fallout() {
            self.last_action = Action::Move;
        } else if self.compute_fall() {
            self.last_action = Action::Fall;
        }
    }

    /// Applies last round's pending moves, then checks who died as a result.
    fn prepare_round(&mut self) {
        // C# frees every old place, then occupies every new one; one pass of
        // step_masked leaves the same grid (see there).
        let count = self.model_count();
        for i in 0..count {
            self.occupy_new_pos(i);
        }

        self.last_dead_count = 0;
        let last_action = self.last_action;
        for i in 0..count {
            if self.check_dead(i, last_action) {
                self.last_dead_count += 1;
            }
        }

        for i in 0..count {
            self.change_state(i);
        }
    }

    /// Lets goal_escape/goal_out models walk toward and through the border.
    ///
    /// Only those models, in index order (`goal_models`): every other model's
    /// action_out does nothing and returns its out_depth, which only the goal
    /// branch ever writes, so it stays 0 (solver/docs/046).
    fn fallout(&mut self) -> bool {
        let mut went_out = false;
        for g in 0..self.goal_models.len() {
            let i = self.goal_models[g];
            if !self.models[i].is_lost && self.action_out(i) > 0 {
                went_out = true;
            }
        }

        went_out
    }

    /// Applies exactly one move symbol and settles the room completely, leaving
    /// it fresh. Port of Room::loadMove() ("let object to fall fast"), which is
    /// how the original replays a recorded solution.
    ///
    /// This is also the search's edge function. The original settles BEFORE
    /// applying and leaves the consequences to the next call; this settles
    /// after, so that every state a search touches is a settled one. The two
    /// produce the same sequence of settled states because [`Room::reset`] also
    /// settles (a room's items can start unsupported, which is the load-time
    /// settling the player sees) and settling is idempotent on an already-fresh
    /// room. The one thing that is NOT idempotent is a corpse's removal
    /// countdown, and that only matters in states a solver has already pruned
    /// (a dead fish fails its goal - see [`Room::is_solvable`]).
    ///
    /// On a rejected move the room is unchanged except for TouchDir, which
    /// set_touched records on whatever was pushed against. That is write-only as
    /// far as physics goes (the next round's occupy_new_pos clears it), but a
    /// search must therefore leave TouchDir out of its state key.
    ///
    /// Returns false if no unit owns the symbol, or the move it names is
    /// blocked. Panics if settling does not converge (a physics bug).
    pub fn apply_move(&mut self, symbol: char) -> bool {
        // Turns and swims into open water skip the round entirely (review P2).
        if self.use_fast_path
            && let Some(turn) = self.try_fast_move(symbol)
        {
            self.last_move_was_fast = true;
            self.last_move_was_turn = turn;
            return true;
        }

        self.last_move_was_fast = false;
        self.last_move_was_turn = false;

        if !self.make_move(symbol) {
            return false;
        }

        self.last_action = Action::Move;
        self.settle_all();
        true
    }

    /// [`Room::apply_move`] that calls `observe` after every physics round of
    /// the settle (the corridor search's coverage, ff-search `corridor`). It
    /// never takes the fast path, which skips the rounds: the states it
    /// reaches are the same, only the rounds in between become visible.
    /// Not for the search's hot loop.
    pub fn apply_move_observed(&mut self, symbol: char, observe: &mut dyn FnMut(&Room)) -> bool {
        self.last_move_was_fast = false;
        self.last_move_was_turn = false;

        if !self.make_move(symbol) {
            return false;
        }

        self.last_action = Action::Move;
        if !self.settle_rounds_with(observe) {
            self.settle_did_not_converge();
        }

        true
    }

    /// Resolves every pending fall and border crossing until nothing is left
    /// ([`Room::is_fresh`]). Bounded defensively: a real level can never fall
    /// forever, so hitting the cap means a bug, not a big level - this panics
    /// with the C# InvalidOperationException message.
    pub fn settle_all(&mut self) {
        if !self.settle_rounds() {
            self.settle_did_not_converge();
        }
    }

    /// [`Room::settle_all`] returning the cap as an error (used at build time),
    /// calling `observe` after every round.
    #[inline(always)]
    pub(crate) fn try_settle_all_with<F: FnMut(&Room)>(&mut self, observe: F) -> Result<()> {
        if self.settle_rounds_with(observe) { Ok(()) } else { Err(Error::InvalidOperation(self.settle_message())) }
    }

    /// The settle loop; false if it hit the cap.
    #[inline(always)]
    fn settle_rounds(&mut self) -> bool {
        // A no-op observer monomorphises to the plain loop: the hot path is unchanged.
        self.settle_rounds_with(|_| {})
    }

    /// The settle loop, calling `observe` after every round (every
    /// [`Room::begin_fall`], so every cell a falling item passes is seen);
    /// false if it hit the cap.
    #[inline(always)]
    fn settle_rounds_with<F: FnMut(&Room)>(&mut self, mut observe: F) -> bool {
        let mut rounds = 0;
        loop {
            self.begin_fall();
            observe(self);
            rounds += 1;
            if rounds > MAX_SETTLE_ROUNDS {
                return false;
            }

            if self.is_fresh() {
                return true;
            }
        }
    }

    fn settle_message(&self) -> String {
        format!("{}: settling did not converge - possible infinite fall loop", self.level.name)
    }

    #[cold]
    #[inline(never)]
    fn settle_did_not_converge(&self) -> ! {
        panic!("{}", self.settle_message())
    }
}
