//! Port of `LevelReduction.cs`: works out which of a level's models can never
//! move, so the search can treat them as scenery - they drop out of the state
//! key (shrinking the state space) and become part of the wall grid the
//! heuristic relaxes over (sharpening the bound).
//!
//! The rule grows the set of models that *might* move, starting from none, and
//! freezes whatever is left over; it is [`StuckAnalysis::mobile`] run on the
//! settled opening position (see that module and solver/docs/012, 013).
//!
//! Freezing only affects the state key and the heuristic. Every edge a search
//! follows is still a real `Room::apply_move`, and the goal test is still the
//! real `Room::is_solved`, so an error here can cost optimality or a solution,
//! never correctness.

use std::sync::Arc;

use ff_physics::{Level, Room};

use crate::stuck_analysis::StuckAnalysis;

#[derive(Clone, Debug)]
pub struct LevelReduction {
    level: Arc<Level>,

    frozen: Vec<bool>,

    // Where each analysis-frozen model stands in the settled opening.
    frozen_x: Vec<i16>,
    frozen_y: Vec<i16>,

    /// Cells occupied by something that can never move (row-major).
    pub walls: Vec<bool>,

    /// Models that can still change - the state key's contents.
    pub mobile_models: Vec<usize>,

    /// Models proven immobile beyond those `Level::mutable_models` already drops.
    pub frozen_models: Vec<usize>,
}

impl LevelReduction {
    fn new(
        level: &Arc<Level>,
        walls: Vec<bool>,
        mobile_models: Vec<usize>,
        frozen_models: Vec<usize>,
    ) -> ff_physics::Result<LevelReduction> {
        let opening = Room::new(level.clone())?;
        let frozen_x = frozen_models.iter().map(|&m| opening.state(m).x).collect();
        let frozen_y = frozen_models.iter().map(|&m| opening.state(m).y).collect();

        let mut frozen = vec![true; level.models.len()];
        for &i in &mobile_models {
            frozen[i] = false;
        }

        for unit in level.units.iter() {
            frozen[unit.model] = false;
        }

        Ok(LevelReduction { level: level.clone(), frozen, frozen_x, frozen_y, walls, mobile_models, frozen_models })
    }

    /// The level this reduction was computed for.
    pub fn level(&self) -> &Arc<Level> {
        &self.level
    }

    /// Bytes of a state key over [`LevelReduction::mobile_models`].
    pub fn state_key_size(&self) -> usize {
        self.mobile_models.len() * 5
    }

    /// Whether this model is scenery to the search - proven immobile either by
    /// the type rules or by the analysis. (The border is frozen.)
    #[inline]
    pub fn is_frozen(&self, model: usize) -> bool {
        self.frozen[model]
    }

    /// C# `ThrowIfFrozenMoved`: `Err(message)` (the C# exception text) if a
    /// model this reduction froze has moved in `room`. Called by the searches
    /// after every move they apply. Freezing is the one input a search takes on
    /// trust (frozen models are never restored when it undoes a move), so a
    /// wrong analysis must stop the search rather than corrupt it (review C6).
    /// C# throws `InvalidOperationException`; the caller decides whether to
    /// propagate or panic.
    pub fn throw_if_frozen_moved(&self, room: &Room) -> Result<(), String> {
        for i in 0..self.frozen_x.len() {
            let model = self.frozen_models[i];
            let m = room.state(model);
            if m.x != self.frozen_x[i] || m.y != self.frozen_y[i] {
                return Err(format!(
                    "{}: model {} ({}) was proven immobile by the level reduction but moved to ({},{}) - the \
                     reduction is unsound here; rerun with the type-level reduction (LevelReduction.Safe)",
                    self.level.name, model, self.level.models[model].kind, m.x, m.y
                ));
            }
        }

        Ok(())
    }

    /// A reduction with a chosen frozen set - for tests that need a
    /// deliberately wrong one (C# `internal WithFrozen`).
    #[doc(hidden)]
    pub fn with_frozen(level: &Arc<Level>, frozen_models: &[usize]) -> ff_physics::Result<LevelReduction> {
        let mobile: Vec<usize> = level.mutable_models.iter().copied().filter(|m| !frozen_models.contains(m)).collect();
        let mut is_mobile = vec![false; level.models.len()];
        for &m in &mobile {
            is_mobile[m] = true;
        }

        let room = Room::new(level.clone())?;
        let walls = StuckAnalysis::solid_cells(level, &room, &is_mobile);
        Self::new(level, walls, mobile, frozen_models.to_vec())
    }

    /// The type-level reduction only: drops what the model kinds alone prove
    /// immobile (each level's room shape, mainly). Always sound, and weak.
    pub fn safe(level: &Arc<Level>) -> ff_physics::Result<LevelReduction> {
        let mut none = vec![false; level.models.len()];
        for &i in level.mutable_models.iter() {
            none[i] = true;
        }

        for unit in level.units.iter() {
            none[unit.model] = true;
        }

        let room = Room::new(level.clone())?;
        let walls = StuckAnalysis::solid_cells(level, &room, &none);
        Self::new(level, walls, level.mutable_models.to_vec(), Vec::new())
    }

    /// The full analysis, checked against a known solution and dropped back to
    /// [`LevelReduction::safe`] if that solution moves (or loses, or takes out)
    /// a model the analysis froze. Where a real solution demonstrably
    /// contradicts the analysis, the evidence wins.
    pub fn verified(level: &Arc<Level>, known_solution: Option<&str>) -> ff_physics::Result<LevelReduction> {
        Self::verify_against(level, Self::compute(level)?, known_solution)
    }

    /// The body of [`LevelReduction::verified`] with the analysis passed in (not
    /// in C#, which inlines it): lets a test check the fallback with a
    /// deliberately wrong reduction from [`LevelReduction::with_frozen`], since
    /// no corpus level triggers it.
    #[doc(hidden)]
    pub fn verify_against(
        level: &Arc<Level>,
        full: LevelReduction,
        known_solution: Option<&str>,
    ) -> ff_physics::Result<LevelReduction> {
        let Some(known_solution) = known_solution else {
            return Ok(full);
        };
        if full.frozen_models.is_empty() {
            return Ok(full);
        }

        let mut room = Room::new(level.clone())?;

        // Against the settled opening, not ModelDef.x/y (solver/docs/012).
        let count = level.model_count();
        let start_x: Vec<i16> = (0..count).map(|i| room.state(i).x).collect();
        let start_y: Vec<i16> = (0..count).map(|i| room.state(i).y).collect();

        for symbol in known_solution.chars() {
            if !room.apply_move(symbol) {
                break;
            }

            for &model in &full.frozen_models {
                let m = room.state(model);
                if m.x != start_x[model] || m.y != start_y[model] || m.is_lost || m.is_out {
                    return Self::safe(level);
                }
            }
        }

        Ok(full)
    }

    /// The analysis on the opening position (no verification).
    pub fn compute(level: &Arc<Level>) -> ff_physics::Result<LevelReduction> {
        // The opening position is just one state, so this is StuckAnalysis run
        // on it - one implementation (solver/docs/012).
        let room = Room::new(level.clone())?;
        let mobile = StuckAnalysis::mobile(level, &room, false);

        let mut mobile_list = Vec::new();
        let mut frozen_list = Vec::new();
        for &i in level.mutable_models.iter() {
            if mobile[i] {
                mobile_list.push(i);
            } else {
                frozen_list.push(i);
            }
        }

        let walls = StuckAnalysis::solid_cells(level, &room, &mobile);
        Self::new(level, walls, mobile_list, frozen_list)
    }
}

impl std::fmt::Display for LevelReduction {
    /// C# `ToString()`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {} mobile, {} frozen (of {} type-mutable)",
            self.level.name,
            self.mobile_models.len(),
            self.frozen_models.len(),
            self.level.mutable_models.len()
        )
    }
}
