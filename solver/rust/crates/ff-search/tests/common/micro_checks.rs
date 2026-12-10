//! Port of `Micro/MicroChecks.cs`: the checks themselves, as plain functions
//! returning what went wrong, so the curated suite (`micro_tests.rs`) and the
//! fuzzer (`micro_fuzzer`) apply exactly the same rules.
//!
//! Not ported (the experimental solvers stay C#-only): `ExactRouter`
//! (`InertRouter`) and `Footprint` (`LayoutFootprint`), with their helpers.

use std::sync::Arc;

use ff_physics::{GoalKind, Level, Room, RoomSnapshot, SolutionValidator, Weight};
use ff_search::exit_heuristic::ExitHeuristic;
use ff_search::item_symmetry::ItemSymmetry;
use ff_search::level_reduction::LevelReduction;
use ff_search::relaxed_distance::RelaxedDistance;
use ff_search::solver::{SolveResult, Solver};
use ff_search::state_key_codec::StateKeyCodec;
use ff_search::stuck_analysis::StuckAnalysis;

use super::reference_bfs::{INFINITE, StateGraph};
use super::{MicroVariant, Promise, n0};

/// A violation, and the open finding it is explained by (`None`: unexplained -
/// a new bug).
#[derive(Clone, Debug)]
pub struct Violation {
    pub message: String,
    pub cause: Option<String>,
}

fn violation(message: String) -> Violation {
    Violation { message, cause: None }
}

fn room_of(level: &Arc<Level>) -> Room {
    Room::new(Arc::clone(level)).unwrap_or_else(|e| panic!("{}: {e}", level.name))
}

fn reduction_of(level: &Arc<Level>) -> LevelReduction {
    LevelReduction::compute(level).unwrap_or_else(|e| panic!("{}: {e}", level.name))
}

/// Matrix cell: the variant held to its promise. `require_solved` makes a
/// Valid variant fail when it returns nothing on a solvable level.
pub fn matrix(
    level: &Arc<Level>,
    optimum: Option<i32>,
    variant: &MicroVariant,
    result: &SolveResult,
    require_solved: bool,
) -> Option<String> {
    let place = format!("{}: {}, expanded {}", variant.id, result.status, n0(result.expanded));

    if let Some(moves) = &result.moves
        && !SolutionValidator::validate(&mut room_of(level), moves).solved
    {
        return Some(format!("{place}: the returned solution does not replay"));
    }

    let Some(optimum) = optimum else {
        if result.solved() {
            return Some(format!("{place}: claims a solution to an unsolvable level"));
        }

        if variant.promise == Promise::Optimal
            && !result.status.starts_with("exhausted")
            && !result.status.starts_with("unsolvable")
        {
            return Some(format!("{place}: a complete search should prove there is no solution"));
        }

        return None;
    };

    let Some(moves) = &result.moves else {
        return if variant.promise == Promise::Valid && !require_solved {
            None
        } else {
            Some(format!("{place}: no solution, the optimum is {optimum}"))
        };
    };

    let length = moves.encode_utf16().count() as i32;
    if length < optimum {
        return Some(format!("{place}: {length} moves is shorter than the proven optimum {optimum}"));
    }

    match variant.promise {
        Promise::Optimal if length != optimum => Some(format!("{place}: optimum is {optimum}, got {length}")),
        Promise::Optimal if !result.optimal => Some(format!("{place}: right length but not claimed optimal")),
        Promise::Bounded if length > (variant.weight * optimum as f64).floor() as i32 => {
            Some(format!("{place}: {length} moves exceeds weight {} x optimum {optimum}", variant.weight))
        }
        _ => None,
    }
}

/// h(s) <= d*(s) in every state that can still be finished.
pub fn admissible(graph: &StateGraph) -> Vec<Violation> {
    let reduction = reduction_of(&graph.level);
    let heuristic = ExitHeuristic::new(&graph.level, &reduction);
    let mut room = room_of(&graph.level);
    let mut violations = Vec::new();

    for i in 0..graph.count() {
        if !graph.solvable[i] || graph.solved[i] || graph.distance_to_goal[i] == INFINITE {
            continue;
        }

        room.restore_from(&graph.states[i]);
        let h = heuristic.estimate(&room);
        if h > graph.distance_to_goal[i] {
            violations.push(violation(format!("h={h} > d*={} at {}", graph.distance_to_goal[i], describe(&room))));
        }
    }

    violations
}

/// h(s) <= h(t) + 1 along every edge between living states.
pub fn consistent(graph: &StateGraph) -> Vec<Violation> {
    let reduction = reduction_of(&graph.level);
    let heuristic = ExitHeuristic::new(&graph.level, &reduction);
    let mut room = room_of(&graph.level);

    let mut h = vec![0i32; graph.count()];
    for i in 0..graph.count() {
        room.restore_from(&graph.states[i]);
        // A finished room is queued with h = 0, whatever the estimate says (Solver.Solve).
        h[i] = if graph.solved[i] { 0 } else { heuristic.estimate(&room) };
    }

    let mut violations = Vec::new();
    for s in 0..graph.count() {
        for &(symbol, t) in graph.edges[s].iter() {
            if !graph.solvable[t] || h[s] >= RelaxedDistance::UNREACHABLE || h[t] >= RelaxedDistance::UNREACHABLE {
                continue;
            }

            if h[s] > h[t] + 1 {
                room.restore_from(&graph.states[s]);
                violations.push(violation(format!("'{symbol}': h {} -> {} from {}", h[s], h[t], describe(&room))));
            }
        }
    }

    violations
}

/// No frozen model moves in any generated state (pruned ones included).
pub fn reduction(graph: &StateGraph) -> Vec<Violation> {
    let reduction = reduction_of(&graph.level);
    let mut room = room_of(&graph.level);
    room.restore_from(&graph.states[0]);
    let start: Vec<(usize, (i16, i16))> =
        reduction.frozen_models.iter().map(|&m| (m, (room.state(m).x, room.state(m).y))).collect();

    let mut violations = Vec::new();
    for i in 0..graph.count() {
        room.restore_from(&graph.states[i]);
        for &(model, at) in &start {
            let m = room.state(model);
            if (m.x, m.y) != at || m.is_out || m.is_lost {
                violations.push(violation(format!(
                    "frozen model {model} moved to ({},{}) at {}",
                    m.x,
                    m.y,
                    describe(&room)
                )));
            }
        }
    }

    violations
}

/// The stuck-item rule never condemns a state that can still be finished.
/// Asks the solver's own `NoWayOut` - cache included, on one solver for the
/// whole graph, in the oracle's order.
pub fn stuck(graph: &StateGraph) -> Vec<Violation> {
    let mut probe = SolverProbe::new(Solver::new(&graph.level, None).unwrap());
    let mut violations = Vec::new();

    for i in 0..graph.count() {
        if graph.solved[i] || graph.distance_to_goal[i] == INFINITE {
            continue;
        }

        if probe.no_way_out(&graph.states[i]) {
            violations.push(violation(format!(
                "d*={}, condemned at {}",
                graph.distance_to_goal[i],
                describe(probe.room())
            )));
        }
    }

    violations
}

/// Merging identical items (docs/022) is sound: in every state, swapping
/// which identical item stands where changes nothing the physics can tell.
pub fn symmetry_sound(graph: &StateGraph) -> Vec<Violation> {
    let level = &graph.level;
    let mobile = reduction_of(level).mobile_models;
    let classes = ItemSymmetry::classes(level, &mobile);
    let mut violations = Vec::new();
    if classes.is_empty() {
        return violations;
    }

    let mut codec = StateKeyCodec::new(level, &mobile);
    codec.set_canonical(true);
    let mut a = room_of(level);
    let mut b = room_of(level);
    let mut symbols = vec!['\0'; a.move_symbol_count()];
    let symbol_count = a.get_move_symbols(&mut symbols);
    let mut wide = vec![0u8; mobile.len() * 5];
    let mut rotated = vec![0u8; mobile.len() * 5];
    let mut key_a = vec![0u8; mobile.len() * 5];
    let mut key_b = vec![0u8; mobile.len() * 5];
    let mut compact_a = vec![0u8; codec.compact_size()];
    let mut compact_b = vec![0u8; codec.compact_size()];

    for i in 0..graph.count() {
        if graph.solved[i] {
            continue;
        }

        a.restore_from(&graph.states[i]);
        a.write_state_key_for(&mut wide, &mobile);
        rotated.copy_from_slice(&wide);
        for members in &classes {
            for k in 0..members.len() {
                let from = members[(k + 1) % members.len()] * 5;
                let to = members[k] * 5;
                rotated[to..to + 5].copy_from_slice(&wide[from..from + 5]);
            }
        }

        for &symbol in &symbols[..symbol_count] {
            a.restore_from(&graph.states[i]);
            b.restore_from(&graph.states[i]);
            b.restore_mobile(&rotated, &mobile);

            let moved_a = a.apply_move(symbol);
            let moved_b = b.apply_move(symbol);
            let mut what = None;
            if moved_a != moved_b {
                what = Some(format!("move allowed {} vs {}", cs_bool(moved_a), cs_bool(moved_b)));
            } else if moved_a {
                a.write_state_key_for(&mut key_a, &mobile);
                b.write_state_key_for(&mut key_b, &mobile);
                codec.encode(&key_a, &mut compact_a);
                codec.encode(&key_b, &mut compact_b);
                if a.is_solved() != b.is_solved()
                    || a.is_solvable() != b.is_solvable()
                    || a.cannot_move() != b.cannot_move()
                {
                    what = Some("solved/solvable/can-move differ".to_string());
                } else if compact_a != compact_b {
                    what = Some(format!("outcomes differ: {} vs {}", describe(&a), describe(&b)));
                }
            }

            if let Some(what) = what {
                a.restore_from(&graph.states[i]);
                violations.push(violation(format!("'{symbol}' from {}: {what}", describe(&a))));
            }
        }
    }

    violations
}

/// The estimate with the stuck-wall distances (docs/021) never exceeds the
/// true distance d*, through the solver's own detector and cache, in the
/// oracle's order.
pub fn stuck_estimate(graph: &StateGraph) -> Vec<Violation> {
    let mut probe = SolverProbe::new(Solver::new(&graph.level, None).unwrap());
    let mut violations = Vec::new();

    for i in 0..graph.count() {
        if !graph.solvable[i] || graph.solved[i] || graph.distance_to_goal[i] == INFINITE {
            continue;
        }

        let h = probe.stuck_estimate(&graph.states[i]);
        if h > graph.distance_to_goal[i] {
            violations.push(violation(format!(
                "h={h} > d*={} at {}",
                graph.distance_to_goal[i],
                describe(probe.room())
            )));
        }
    }

    violations
}

/// The stuck-item detector gives on every state the answer the same rule
/// gives computed the slow, direct way with `StuckAnalysis`.
pub fn stuck_detector_agrees(graph: &StateGraph) -> Vec<Violation> {
    let level = &graph.level;
    let solver = Solver::new(level, None).unwrap();
    let reduction = solver.reduction().clone();
    let mut probe = SolverProbe::new(solver);
    let goal_out: Vec<usize> = reduction
        .mobile_models
        .iter()
        .copied()
        .filter(|&m| !level.models[m].is_alive && level.models[m].goal == GoalKind::Out)
        .collect();
    let mut violations = Vec::new();

    for i in 0..graph.count() {
        if graph.solved[i] {
            continue;
        }

        let fast = probe.no_way_out(&graph.states[i]);
        let direct = direct_no_way_out(level, probe.room(), &reduction, &goal_out);
        if fast != direct {
            violations.push(violation(format!(
                "detector {}, direct {} at {}",
                cs_bool(fast),
                cs_bool(direct),
                describe(probe.room())
            )));
        }
    }

    violations
}

fn direct_no_way_out(level: &Level, room: &Room, reduction: &LevelReduction, goal_out: &[usize]) -> bool {
    let mobile = StuckAnalysis::mobile(level, room, true);
    if goal_out.iter().any(|&m| !mobile[m] && !room.state(m).is_out) {
        return true;
    }

    let mut solid = StuckAnalysis::solid_cells(level, room, &mobile);
    let mut extra = false;
    for c in 0..solid.len() {
        extra |= solid[c] && !reduction.walls[c];
        solid[c] |= reduction.walls[c];
    }

    if !extra {
        return false;
    }

    for unit in &level.units {
        let s = room.state(unit.model);
        if !matches!(level.models[unit.model].goal, GoalKind::Escape | GoalKind::Out)
            || s.is_out
            || !s.is_alive
            || (s.x as i32 as u32) >= level.width as u32
            || (s.y as i32 as u32) >= level.height as u32
        {
            continue;
        }

        if !StuckAnalysis::can_still_leave(level, room, &solid, unit.model)
            [(s.y as i32 * level.width + s.x as i32) as usize]
        {
            return true;
        }
    }

    false
}

/// Where every model is, compactly - enough to redraw the state by hand.
pub fn describe(room: &Room) -> String {
    let level = room.level();
    let mut text = String::from("[");
    for i in 0..room.model_count() {
        if level.models[i].weight == Weight::Fixed && !level.models[i].is_alive {
            continue;
        }

        let m = room.state(i);
        if m.is_out {
            text.push_str(&format!(" {i}:out"));
        } else {
            let facing = if level.models[i].is_alive { if m.is_left { "<" } else { ">" } } else { "" };
            text.push_str(&format!(" {i}:({},{}){facing}", m.x, m.y));
        }
    }

    text.push_str(" ]");
    text
}

/// C# `bool.ToString()`.
pub fn cs_bool(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}

/// Drives a [`Solver`]'s private `NoWayOut` / `StuckEstimate` on arbitrary
/// states (C# `SolverProbe`, which uses reflection; here the solver's
/// `#[doc(hidden)]` hooks).
pub struct SolverProbe {
    solver: Solver,
}

impl SolverProbe {
    pub fn new(solver: Solver) -> SolverProbe {
        SolverProbe { solver }
    }

    pub fn room(&self) -> &Room {
        self.solver.room()
    }

    pub fn no_way_out(&mut self, state: &RoomSnapshot) -> bool {
        self.solver.room_mut().restore_from(state);
        self.solver.write_key();
        self.solver.no_way_out()
    }

    /// The solver's estimate of a state with the stuck-item rule on.
    pub fn stuck_estimate(&mut self, state: &RoomSnapshot) -> i32 {
        self.solver.room_mut().restore_from(state);
        self.solver.write_key();
        self.solver.stuck_estimate()
    }
}
