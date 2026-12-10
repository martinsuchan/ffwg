//! Port of `Room.cs` and its partial files: one submodule per partial
//! (`controls`, `fast_path`, `landslip`, `round`, `rules`, `state`), each
//! adding an `impl Room` block, so the code reads side by side with the C#.
//!
//! Error policy (C# throws, Rust):
//! - [`Room::new`] returns `Result`: a model placed on an occupied cell
//!   (`InvalidDataException`) or a load-time settle that does not converge
//!   (`InvalidOperationException`) is an error in the level data.
//! - Everything after construction panics where C# throws: [`Room::reset`]
//!   (cannot fail once `new` succeeded on the same level), [`Room::settle_all`]
//!   / [`Room::apply_move`] past the 1000-round cap, and a resist-arena
//!   overflow. Each is a physics bug, never a property of a big level; the CLI
//!   turns a panic into `error: <message>` and exit code 3, like C#'s catch-all.

mod controls;
mod fast_path;
mod landslip;
mod round;
mod rules;
mod state;

use std::sync::Arc;

use crate::enums::{Action, Dir, GoalKind, Weight};
use crate::error::{Error, Result};
use crate::level::Level;
use crate::model_state::ModelState;
use crate::scratch::{Frame, ModelCollector, ResistArena};
use crate::shape::Shape;

pub use state::RoomSnapshot;

#[doc(hidden)]
pub use rules::OnCond;

/// Rounds a dead model stays masked and solid before it is unmasked and
/// removed - port of EffectDisintegrate's pixel-dissolve counter
/// (ceil(400/30) = 14 render frames, counted here in physics rounds).
/// See docs/011.
///
/// A solver normally prunes the moment a fish dies (both fish goals fail on
/// death, so [`Room::is_solvable`] goes false), which makes this unreachable in
/// practice - it is ported anyway so that any state the search does keep
/// behaves exactly like the game.
const DEATH_REMOVE_ROUNDS: u8 = 14;

const MAX_SETTLE_ROUNDS: i32 = 1000;

/// One playable room: the occupancy grid plus every model's live state, and the
/// round pipeline that drives them. Port of legacy/src/level/Room.h/.cpp merged
/// with Field.cpp and MarkMask.cpp (web/src/game/{Room,Field,MarkMask}.ts) - the
/// rules themselves live in `rules`, gravity in `landslip`, and move symbols in
/// `controls`, all `impl Room` blocks of this type.
///
/// Merged rather than mirrored as separate types on purpose: Field/MarkMask are
/// per-model objects in the original that exist only to reach the one shared
/// grid, and collapsing them removes an indirection from the hottest inner loop
/// (getResist) without changing any behaviour.
///
/// Dropped vs. the browser port, because the solver has no player and no
/// screen: input handling, the active-fish switching scheme, animation state and
/// the visual move-streak. What remains is exactly the simulation - moving,
/// pushing, falling, dying, escaping - plus the win/lose predicates.
/// See solver/docs/001.
///
/// Holds an `Arc<Level>`: a search builds one Room per thread on one shared
/// level. Model indices are `usize`; the grid holds `i16` with `-1` =
/// [`Room::EMPTY`].
pub struct Room {
    level: Arc<Level>,

    field: Box<[i16]>,
    models: Box<[ModelState]>,
    arena: ResistArena,
    pads: ModelCollector,
    falling: ModelCollector,
    heavier: ModelCollector,
    stoned: Box<[bool]>,
    cell_offsets: Box<[Box<[i32]>]>,

    width: i32,
    height: i32,
    border_index: usize,

    last_action: Action,
    last_impact: Weight,
    fast_falling: bool,
    step_count: i32,
    last_dead_count: i32,

    use_fast_path: bool,
    last_move_was_fast: bool,
    last_move_was_turn: bool,

    // Room.FastPath.cs: shape bounds relative to the anchor, per model, for the
    // edge test, and the models that would walk out by themselves at an edge.
    min_mark_x: Box<[i8]>,
    min_mark_y: Box<[i8]>,
    max_mark_x: Box<[i8]>,
    max_mark_y: Box<[i8]>,
    goal_models: Box<[usize]>,

    // Room.State.cs: which models a restore has to re-stamp (reused buffer).
    restore_moved: Vec<bool>,
}

impl std::fmt::Debug for Room {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Room")
            .field("level", &self.level.name)
            .field("step_count", &self.step_count)
            .field("is_fresh", &self.is_fresh())
            .finish_non_exhaustive()
    }
}

/// `Field::getModel` over explicit parts, so the slow (bounds-tested) paths can
/// read the grid while a shape is borrowed from the level.
#[inline(always)]
fn get_model_in(field: &[i16], width: i32, height: i32, border: usize, x: i32, y: i32) -> i32 {
    if (x as u32) < (width as u32) && (y as u32) < (height as u32) {
        field[(y * width + x) as usize] as i32
    } else {
        border as i32
    }
}

impl Room {
    /// Empty water. Stored in the grid; never a model index.
    pub const EMPTY: i32 = -1;

    /// Builds the room and settles it ([`Room::reset`]). Errors if a model
    /// starts on an occupied cell or the load-time settle does not converge.
    pub fn new(level: Arc<Level>) -> Result<Room> {
        let width = level.width;
        let height = level.height;
        let border_index = level.border_index();
        let slots = level.models.len();

        // Each model's cells as offsets into the grid, for stamping a shape that
        // lies wholly inside the room without a bounds test per cell.
        let cell_offsets: Box<[Box<[i32]>]> = level
            .models
            .iter()
            .map(|def| {
                let shape = &def.shape;
                (0..shape.mark_count()).map(|m| shape.mark_y[m] as i32 * width + shape.mark_x[m] as i32).collect()
            })
            .collect();

        let cells = (width.max(0) as usize) * (height.max(0) as usize);
        let mut room = Room {
            field: vec![Self::EMPTY as i16; cells].into_boxed_slice(),
            models: vec![ModelState::default(); slots].into_boxed_slice(),
            arena: ResistArena::new(slots, width.max(height).max(0) as usize),
            pads: ModelCollector::new(slots),
            falling: ModelCollector::new(slots),
            heavier: ModelCollector::new(slots),
            stoned: vec![false; slots].into_boxed_slice(),
            cell_offsets,
            width,
            height,
            border_index,
            last_action: Action::No,
            last_impact: Weight::None,
            fast_falling: false,
            step_count: 0,
            last_dead_count: 0,
            use_fast_path: true,
            last_move_was_fast: false,
            last_move_was_turn: false,
            min_mark_x: Box::new([]),
            min_mark_y: Box::new([]),
            max_mark_x: Box::new([]),
            max_mark_y: Box::new([]),
            goal_models: Box::new([]),
            restore_moved: Vec::new(),
            level,
        };

        room.init_fast_path();
        room.try_reset()?;
        Ok(room)
    }

    /// The level this room plays.
    #[inline(always)]
    pub fn level(&self) -> &Level {
        &self.level
    }

    /// The shared level, for building another room on it (another thread).
    pub fn level_arc(&self) -> &Arc<Level> {
        &self.level
    }

    /// Whether [`Room::apply_move`] may skip the round simulation for moves that
    /// provably change nothing but the moving fish (`fast_path`). On by default;
    /// off only to compare the two paths against each other.
    pub fn use_fast_path(&self) -> bool {
        self.use_fast_path
    }

    pub fn set_use_fast_path(&mut self, value: bool) {
        self.use_fast_path = value;
    }

    /// Whether the last [`Room::apply_move`] took the fast path: a turn or an
    /// inert step, so the moving fish is the only thing that changed - no item
    /// moved and no model's alive / out / lost flags did. A search can reuse
    /// anything it derived from the parent's item layout. False after a full
    /// round, whatever it did.
    #[inline(always)]
    pub fn last_move_was_fast(&self) -> bool {
        self.last_move_was_fast
    }

    /// Whether that fast move was a turn on the spot (as opposed to a step into
    /// open water). Only meaningful when [`Room::last_move_was_fast`] is true;
    /// false after a full round. A search uses it to skip the move that would
    /// turn straight back.
    #[inline(always)]
    pub fn last_move_was_turn(&self) -> bool {
        self.last_move_was_turn
    }

    /// Number of real models (the border excluded) - loop bound everywhere.
    #[inline(always)]
    pub fn model_count(&self) -> usize {
        self.level.model_count()
    }

    /// C# `ref readonly State(model)`.
    #[inline(always)]
    pub fn state(&self, model: usize) -> &ModelState {
        &self.models[model]
    }

    /// Every slot's live state, the border (last) included.
    #[inline(always)]
    pub fn models(&self) -> &[ModelState] {
        &self.models
    }

    /// The occupancy grid, row-major (`y * width + x`): a model index or
    /// [`Room::EMPTY`]. Read-only view for heuristics; [`Room::get_model`] is
    /// the bounds-safe accessor.
    #[doc(hidden)]
    #[inline(always)]
    pub fn field(&self) -> &[i16] {
        &self.field
    }

    /// Nothing is still moving or falling (legacy Room::isFresh()).
    #[inline(always)]
    pub fn is_fresh(&self) -> bool {
        self.last_action == Action::No
    }

    /// Moves successfully applied so far (legacy StepCounter).
    #[inline(always)]
    pub fn step_count(&self) -> i32 {
        self.step_count
    }

    /// Models that died during the most recently finished round.
    pub fn last_dead_count(&self) -> i32 {
        self.last_dead_count
    }

    /// Weight of whatever just landed after falling (legacy Landslip::getImpact()).
    pub fn last_impact(&self) -> Weight {
        self.last_impact
    }

    /// Restores the room to its as-loaded state. Cheaper than building a new
    /// [`Room`] (no shape re-parse, no reallocation), so a search or a batch
    /// verify reuses one instance per thread.
    ///
    /// Panics where C# throws: impossible once [`Room::new`] succeeded on the
    /// same level, since construction runs exactly this.
    pub fn reset(&mut self) {
        if let Err(e) = self.try_reset() {
            panic!("{e}");
        }
    }

    fn try_reset(&mut self) -> Result<()> {
        self.field.fill(Self::EMPTY as i16);
        self.last_action = Action::No;
        self.last_impact = Weight::None;
        self.fast_falling = false;
        self.step_count = 0;
        self.last_dead_count = 0;

        for i in 0..self.models.len() {
            self.reset_model_to_declared(i);
        }

        // legacy Room::addModel -> Rules::takeField, in declaration order: model
        // 0 (the room's wall shape) masks first, then the items on top of it.
        // The border is never masked - it sits out of bounds at (-1,-1), where
        // writes are dropped anyway.
        for i in 0..self.model_count() {
            let (x, y) = (self.models[i].x as i32, self.models[i].y as i32);
            if self.has_placed_resist(i, x, y) {
                return Err(Error::invalid_data(format!(
                    "{}: position is occupied at build: model {i} ({}) at ({x},{y})",
                    self.level.name, self.level.models[i].kind
                )));
            }

            self.mask(i);
        }

        // A room's items can start unsupported - the original settles them at
        // load, before the player gets control (docs/019's "initial level-load
        // input freeze"). Doing it here is what lets apply_move() settle *after*
        // its move and still match the original's settle-before-move order.
        self.try_settle_all()
    }

    // ------------------------------------------------------------ Field --

    /// The model occupying (x, y): a model index, [`Room::EMPTY`] for empty
    /// in-bounds water, or the border index for anything out of bounds. Port of
    /// Field::getModel() - the original's "hack border everywhere in outer
    /// space".
    #[inline(always)]
    pub fn get_model(&self, x: i32, y: i32) -> i32 {
        get_model_in(&self.field, self.width, self.height, self.border_index, x, y)
    }

    // --------------------------------------------------------- MarkMask --

    /// Writes this model's shape into the grid (MarkMask::mask()).
    pub(crate) fn mask(&mut self, model: usize) {
        let shape = &self.level.models[model].shape;
        let (x, y) = (self.models[model].x as i32, self.models[model].y as i32);
        let value = model as i16;
        if is_inside(shape, x, y, self.width, self.height) {
            // Every cell is in range, so the per-cell bounds test is dropped.
            let origin = y * self.width + x;
            let field = &mut self.field;
            for &offset in self.cell_offsets[model].iter() {
                // SAFETY: the shape's whole bounding box at (x, y) lies inside
                // the width x height room (is_inside), and offset is one of the
                // shape's marks (mark_y * width + mark_x with 0 <= mark_x < w,
                // 0 <= mark_y < h), so origin + offset is a cell of the room:
                // 0 <= origin + offset < width * height == field.len(). This is
                // where C# uses Unsafe.Add.
                unsafe {
                    *field.get_unchecked_mut((origin + offset) as usize) = value;
                }
            }

            return;
        }

        for m in 0..shape.mark_count() {
            let (cx, cy) = (x + shape.mark_x[m] as i32, y + shape.mark_y[m] as i32);
            // SetModel(): writes outside the room are dropped.
            if (cx as u32) < (self.width as u32) && (cy as u32) < (self.height as u32) {
                self.field[(cy * self.width + cx) as usize] = value;
            }
        }
    }

    /// Lifts this model out of the grid (MarkMask::unmask()).
    pub(crate) fn unmask(&mut self, model: usize) {
        let shape = &self.level.models[model].shape;
        let (x, y) = (self.models[model].x as i32, self.models[model].y as i32);
        let value = model as i16;
        if is_inside(shape, x, y, self.width, self.height) {
            let origin = y * self.width + x;
            let field = &mut self.field;
            for &offset in self.cell_offsets[model].iter() {
                // SAFETY: as in mask(): the bounding box at (x, y) is inside the
                // room, so every mark's cell index is < field.len(). C# uses
                // Unsafe.Add here.
                let cell = unsafe { field.get_unchecked_mut((origin + offset) as usize) };
                if *cell == value {
                    *cell = Self::EMPTY as i16;
                }
            }

            return;
        }

        for m in 0..shape.mark_count() {
            let (cx, cy) = (x + shape.mark_x[m] as i32, y + shape.mark_y[m] as i32);
            // ClearModel(): only if this model is the one occupying the cell.
            if (cx as u32) < (self.width as u32) && (cy as u32) < (self.height as u32) {
                let cell = &mut self.field[(cy * self.width + cx) as usize];
                if *cell == value {
                    *cell = Self::EMPTY as i16;
                }
            }
        }
    }

    /// Everything (other than this model) occupying the cells its shape would
    /// cover one step along `dir`. Port of MarkMask::getResist(); the returned
    /// frame must be closed by the caller - see [`ResistArena`].
    #[inline(always)]
    pub(crate) fn get_resist(&mut self, model: usize, dir: Dir) -> Frame {
        let (x, y) = (self.models[model].x as i32 + dir.x(), self.models[model].y as i32 + dir.y());
        self.get_placed_resist(model, x, y)
    }

    /// Everything (other than this model) occupying the cells its shape would cover at (lx, ly).
    pub(crate) fn get_placed_resist(&mut self, model: usize, lx: i32, ly: i32) -> Frame {
        let shape = &self.level.models[model].shape;
        let frame = self.arena.open();
        for m in 0..shape.mark_count() {
            let resist = get_model_in(
                &self.field,
                self.width,
                self.height,
                self.border_index,
                lx + shape.mark_x[m] as i32,
                ly + shape.mark_y[m] as i32,
            );
            if resist != Self::EMPTY && resist != model as i32 {
                self.arena.push(frame, resist as usize);
            }
        }

        frame
    }

    /// Allocation-free "is anything in the way at (lx, ly)" - avoids opening a frame just to test emptiness.
    pub(crate) fn has_placed_resist(&self, model: usize, lx: i32, ly: i32) -> bool {
        let shape = &self.level.models[model].shape;
        for m in 0..shape.mark_count() {
            let resist = self.get_model(lx + shape.mark_x[m] as i32, ly + shape.mark_y[m] as i32);
            if resist != Self::EMPTY && resist != model as i32 {
                return true;
            }
        }

        false
    }

    /// A direction leading out of the room with nothing blocking, or [`Dir::No`] (MarkMask::getBorderDir()).
    pub(crate) fn get_border_dir(&mut self, model: usize) -> Dir {
        let (x, y) = (self.models[model].x as i32, self.models[model].y as i32);
        let marks = self.level.models[model].shape.mark_count();
        for m in 0..marks {
            // Re-read per mark: can_move_others needs `&mut self`, so the shape
            // cannot stay borrowed across the loop.
            let shape = &self.level.models[model].shape;
            let (cx, cy) = (x + shape.mark_x[m] as i32, y + shape.mark_y[m] as i32);
            if cx == 0 && self.can_move_others(model, Dir::Left, Weight::Fixed) {
                return Dir::Left;
            }
            if cx == self.width - 1 && self.can_move_others(model, Dir::Right, Weight::Fixed) {
                return Dir::Right;
            }
            if cy == 0 && self.can_move_others(model, Dir::Up, Weight::Fixed) {
                return Dir::Up;
            }
            if cy == self.height - 1 && self.can_move_others(model, Dir::Down, Weight::Fixed) {
                return Dir::Down;
            }
        }

        Dir::No
    }

    /// Every cell of this model's shape is out of the room (MarkMask::isFullyOut()).
    pub(crate) fn is_fully_out(&self, model: usize) -> bool {
        let shape = &self.level.models[model].shape;
        let (x, y) = (self.models[model].x as i32, self.models[model].y as i32);
        for m in 0..shape.mark_count() {
            if self.get_model(x + shape.mark_x[m] as i32, y + shape.mark_y[m] as i32) != self.border_index as i32 {
                return false;
            }
        }

        true
    }

    // ----------------------------------------------------- Cube helpers --

    #[inline(always)]
    pub(crate) fn is_wall(&self, model: usize) -> bool {
        self.models[model].weight >= Weight::Fixed
    }

    /// How much this model can push/hold. Immutable, so it lives on [`crate::ModelDef`].
    #[inline(always)]
    pub(crate) fn power(&self, model: usize) -> Weight {
        self.level.models[model].power
    }

    #[inline(always)]
    pub(crate) fn is_border(&self, model: usize) -> bool {
        model == self.border_index
    }

    #[inline(always)]
    pub(crate) fn should_go_out(&self, model: usize) -> bool {
        matches!(self.level.models[model].goal, GoalKind::Out | GoalKind::Escape)
    }

    /// Port of Goal::isSatisfy() - see [`GoalKind`] for the tri-state mapping.
    pub(crate) fn is_satisfy(&self, model: usize) -> bool {
        let m = &self.models[model];
        match self.level.models[model].goal {
            GoalKind::No => true,
            GoalKind::Out => m.is_out,
            GoalKind::Escape => m.is_out && m.is_alive,
            GoalKind::Alive => m.is_alive,
        }
    }

    /// Port of Goal::isWrong() - this goal can never be satisfied again.
    pub(crate) fn is_wrong(&self, model: usize) -> bool {
        matches!(self.level.models[model].goal, GoalKind::Escape | GoalKind::Alive) && !self.models[model].is_alive
    }

    pub(crate) fn change_die(&mut self, model: usize) {
        self.models[model].is_alive = false;
    }

    /// Going out of the room - immovable while crossing the border (Cube::changeGoingOut()).
    pub(crate) fn change_going_out(&mut self, model: usize) {
        self.models[model].weight = Weight::Fixed;
    }

    pub(crate) fn change_go_out(&mut self, model: usize) {
        self.models[model].is_out = true;
        self.change_remove(model);
    }

    pub(crate) fn change_remove(&mut self, model: usize) {
        let m = &mut self.models[model];
        m.is_lost = true;
        m.weight = Weight::None;
        m.x = -1000;
        m.y = -1000;
    }

    /// A fish just went out through this plug (Cube::decOutCapacity()). Once
    /// spent, the plug stops being an output and becomes a normal light item.
    pub(crate) fn dec_out_capacity(&mut self, model: usize) {
        let m = &mut self.models[model];
        if m.out_capacity > 0 {
            m.out_capacity -= 1;
            if m.out_capacity == 0 {
                m.out_dir = Dir::No;
                m.weight = Weight::Light;
                m.out_capacity = -1;
            }
        }
    }

    // --------------------------------------------------------- Outcomes --

    /// Every goal is currently satisfied and nothing is still moving (Room::isSolved()).
    pub fn is_solved(&self) -> bool {
        if !self.is_fresh() {
            return false;
        }

        for i in 0..self.model_count() {
            if !self.is_satisfy(i) {
                return false;
            }
        }

        true
    }

    /// Every goal can still possibly be satisfied (Room::isSolvable()). Goes
    /// false forever the moment a fish dies - both fish goals require alive - so
    /// this is the search's primary prune.
    pub fn is_solvable(&self) -> bool {
        for i in 0..self.model_count() {
            if self.is_wrong(i) {
                return false;
            }
        }

        true
    }

    /// No fish will ever move again - all dead or already out (Room::cannotMove()).
    pub fn cannot_move(&self) -> bool {
        for unit in self.level.units.iter() {
            if self.will_move(unit.model) {
                return false;
            }
        }

        true
    }

    /// game_setFastFalling(): settle every pending fall in one round (windoze,
    /// docs/035). Stored only, as in C#: SettleAll already settles completely.
    pub fn set_fast_falling(&mut self, value: bool) {
        self.fast_falling = value;
    }

    #[doc(hidden)]
    pub fn fast_falling(&self) -> bool {
        self.fast_falling
    }

    /// model_setBusy(): freeze a fish out of player control (windoze, docs/035).
    pub fn set_busy(&mut self, model: usize, busy: bool) {
        self.models[model].busy = busy;
    }
}

/// Whether the shape's whole bounding box at (x, y) lies inside the room.
#[inline(always)]
pub(crate) fn is_inside(shape: &Shape, x: i32, y: i32, width: i32, height: i32) -> bool {
    x >= 0 && y >= 0 && x + shape.w <= width && y + shape.h <= height
}
