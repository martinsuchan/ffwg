//! Port of `ExitHeuristic.cs`: the lower bound on moves remaining.
//!
//! Every model with goal_escape or goal_out has to reach the border, and
//! [`RelaxedDistance`] measures how far that is in a room stripped down to its
//! immovable walls. Fish distances **add** - one symbol steps exactly one fish.
//! Item distances do **not**: a single push shifts a whole chain and gravity is
//! free, so the bound takes the largest rather than the sum.
//!
//! An infinite distance doubles as a dead-end test: the model cannot reach the
//! border even with every item deleted.

use ff_physics::{GoalKind, Level, Room};

use crate::level_reduction::LevelReduction;
use crate::relaxed_distance::{Plug, RelaxedDistance};

#[derive(Clone, Debug)]
pub struct ExitHeuristic {
    models: Vec<usize>,
    distance: Vec<RelaxedDistance>,
    is_fish: Vec<bool>,
}

impl ExitHeuristic {
    pub fn new(level: &Level, reduction: &LevelReduction) -> ExitHeuristic {
        let mut models = Vec::new();
        let mut distance = Vec::new();
        let mut is_fish = Vec::new();

        // windoze's spuntik: a fish also leaves by pushing into an output plug,
        // which stands where the level declares it while it can let a fish out.
        let plugs: Vec<Plug> = RelaxedDistance::plugs(level).into_iter().map(|(_, p)| p).collect();

        for i in 0..level.model_count() {
            if !matches!(level.models[i].goal, GoalKind::Escape | GoalKind::Out) {
                continue;
            }

            let fish = level.models[i].is_alive;
            models.push(i);
            // A fish swims every cell it travels; a pushed item gets downward
            // steps free, because gravity moves it at no cost in moves.
            distance.push(RelaxedDistance::to_exit(
                level,
                i,
                &reduction.walls,
                !fish,
                if fish { Some(&plugs) } else { None },
            ));
            is_fish.push(fish);
        }

        ExitHeuristic { models, distance, is_fish }
    }

    /// The bound: `max(sum of fish distances, largest item distance)`, or
    /// [`RelaxedDistance::UNREACHABLE`] if any goal model can never get out.
    #[inline]
    pub fn estimate(&self, room: &Room) -> i32 {
        let mut fish_total = 0;
        let mut item_max = 0;

        for i in 0..self.models.len() {
            let m = room.state(self.models[i]);
            if m.is_out {
                continue;
            }

            let d = self.distance[i].at(m.x as i32, m.y as i32, m.is_left);
            if d >= RelaxedDistance::UNREACHABLE {
                return RelaxedDistance::UNREACHABLE;
            }

            if self.is_fish[i] {
                fish_total += d;
            } else if d > item_max {
                item_max = d;
            }
        }

        fish_total.max(item_max)
    }

    /// The item half of [`ExitHeuristic::estimate`] alone: the largest exit
    /// distance over goal items still in the room, or
    /// [`RelaxedDistance::UNREACHABLE`].
    pub fn item_bound(&self, room: &Room) -> i32 {
        let mut item_max = 0;

        for i in 0..self.models.len() {
            if self.is_fish[i] {
                continue;
            }

            let m = room.state(self.models[i]);
            if m.is_out {
                continue;
            }

            let d = self.distance[i].at(m.x as i32, m.y as i32, m.is_left);
            if d >= RelaxedDistance::UNREACHABLE {
                return RelaxedDistance::UNREACHABLE;
            }

            if d > item_max {
                item_max = d;
            }
        }

        item_max
    }

    /// The exit-distance table of a fish that has to leave the room; `None`
    /// for a fish without that goal and for every other model.
    pub fn fish_exit(&self, model: usize) -> Option<&RelaxedDistance> {
        for i in 0..self.models.len() {
            if self.models[i] == model {
                return if self.is_fish[i] { Some(&self.distance[i]) } else { None };
            }
        }

        None
    }

    /// The goal models and their tables, in level order (not in C#; for the
    /// parity dump).
    #[doc(hidden)]
    pub fn tables(&self) -> impl Iterator<Item = (usize, &RelaxedDistance)> {
        self.models.iter().copied().zip(self.distance.iter())
    }
}
