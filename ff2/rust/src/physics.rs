//! The rules of `reference` on bit masks, for search. Both must agree on every move of every
//! room (tests/differential.rs); a rule is changed there first.
//!
//! Objects that can never move (walls and static items) are merged into the grid as `WALL`.
//! The others are the room's *movers*: critters first, in the game's numbering, then items.
//! A set of movers is a u64; bits 62 and 63 stand for the wall.
//!
//! Two simplifications, both checked by replaying every solution in `reference`:
//! - Turning is free, so the direction a critter looks in is not kept. (It can only delay a
//!   critter that leaves by itself while something else falls. The one exception is a snail that
//!   falls out of the room: see `Room::turned`.)
//! - `falling` marks left over from the last move are dropped. The player can always do that
//!   by turning a fish, and they never help.

use crate::level::*;
use crate::reference;
pub use crate::reference::Outcome;
use std::sync::Arc;

const WALL: u8 = 64;
const WALL_BIT: u64 = 1 << 63;
/// What continues a wall up and down from the room. It is in the way like a wall, but nothing
/// rests on it.
const EDGE: u8 = 63;
const EDGE_BIT: u64 = 1 << 62;
/// Grid value -> mask.
const BIT: [u64; 65] = {
    let mut t = [0u64; 65];
    let mut i = 1;
    while i < 65 {
        t[i] = 1 << (i - 1);
        i += 1;
    }
    t
};

/// Iterate over the members of a mask.
macro_rules! each {
    ($i:ident in $m:expr => $body:block) => {
        let mut mask: u64 = $m;
        while mask != 0 {
            let $i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            $body
        }
    };
}

pub struct Mover {
    /// Index in `Level::objects`.
    pub object: usize,
    pub species: Option<Species>,
    pub weight: Weight,
    pub w: i32,
    pub h: i32,
    /// Filled cells relative to the anchor (top left corner).
    pub cells: Box<[i32]>,
    /// Cells next to the shape in each direction.
    pub front: [Box<[i32]>; 4],
    /// Cells in the four-neighbourhood, for dangerous objects.
    around: Box<[i32]>,
    /// Too large to fit into the margin: some of its cells may not exist.
    large: bool,
}

struct Emitter {
    /// Mover it is mounted on, or the wall.
    on: Option<usize>,
    /// Cell relative to the mover's anchor, or absolute.
    cell: i32,
    step: i32,
}

pub struct Star {
    pub cell: i32,
    dangerous: bool,
}

pub struct Rules {
    pub level: Arc<Level>,
    pub stride: i32,
    /// Cells of memory around the room on each side.
    pub margin: i32,
    pub movers: Vec<Mover>,
    pub critters: usize,
    pub stars: Vec<Star>,
    /// Walls and static items.
    pub walls: Vec<u8>,
    /// Cells that exist in the game's grid.
    exists: Vec<bool>,
    inside: Vec<bool>,
    /// A critter other than the turtle dies here.
    deadly: Vec<bool>,
    any_deadly: bool,
    emitters: Vec<Emitter>,
    cell_x: Vec<i16>,
    cell_y: Vec<i16>,
    dir_step: [i32; 4],
    // Sets of movers.
    fish: u64,
    crabs: u64,
    snails: u64,
    big: u64,
    hard: u64,
    floating: u64,
    neutral: u64,
    normal: u64,
    heavy: u64,
    dangerous: u64,
    turtles: u64,
    goals: u64,
    /// Movers whose hold is at least this strong; items hand on any strength.
    cap: [u64; 6],
    /// First cell of the water line's row and of the row below it.
    water: Option<(i32, i32)>,
    goal_area: Vec<bool>,
    /// No beams, no danger, plain goal: a swimming fish meets nothing but stars.
    plain: bool,
    /// Also with what the player can do and the game does not count, and so does not store: a
    /// crab's step in vain where that matters. The game's playback of a solution leaves it out.
    pub uncounted: bool,
    /// Where a snail looks is part of a state, as the moves before left it, and nothing happens
    /// between two moves: exactly what the game's playback does. Else every move of somebody else
    /// is tried with both looks where that matters, so a search finds every solution that plays
    /// back in fewer states, but now and then one that does not.
    pub strict: bool,
    /// Snails that look to the right at the start.
    pub start_looks: u64,
    pub start: State,
    pub start_outcome: Outcome,
    /// Movers in the order the game draws its grid (object order): where two overlap, the
    /// later one owns the cell.
    order: Vec<usize>,
    /// Number of the last fixed object in each cell of `walls`: a mover with a lower number that
    /// got into it is not drawn there.
    wall_object: Vec<u16>,
}

/// A room at rest.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct State {
    /// Anchor cell per mover.
    pub pos: Vec<i32>,
    /// Snails only.
    pub stick: Vec<Dir>,
    pub placed: u64,
    /// Stars not collected yet.
    pub stars: u64,
    /// Cells with more than one mover, or with a mover that the game's grid has lost there, and
    /// the grid's value in them, by cells. Nearly always empty: a load has to sink into a
    /// critter first. The game then draws only what moves, so its grid remembers the past.
    pub odd: Vec<(u16, u8)>,
    /// Snails in the room that look to the right. Only with `Rules::strict`, else 0.
    pub looks: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Idle,
    Move,
    Fall,
    StepUp(Dir),
    StepDown,
    OuterCorner(i32),
}

/// Working copy of a room: load a state, make a step, read the result, undo.
pub struct Room<'a> {
    pub rules: &'a Rules,
    grid: Vec<u8>,
    pub state: State,
    base: State,
    /// Movers that changed since `base`.
    dirty: u64,
    falling: u64,
    disturbed: u64,
    action: Action,
    actor: usize,
    dying: bool,
    solved: bool,
    /// Set when `step` took the short way for a fish in open water.
    pub swam: bool,
    /// The state drawn has some `odd` cells.
    overlap: bool,
    /// Some cells were odd since the base state, so something may even have gone through a wall.
    shared: bool,
    /// An item is outside in `base`, but still counts: a snail held it there and left after it
    /// was looked at. It goes at the next event, and any turn of a fish or a snail is one, so
    /// that is done at once where it can be.
    waiting: bool,
    /// A mover was just drawn over a cell of another one.
    clash: bool,
    /// For `survey`: zeros, and a list to use again.
    covers: Vec<u8>,
    spare: Vec<(u16, u8)>,
    /// Crab and direction of a step in vain from `base`, once it was looked for.
    vain: Option<Option<(usize, Dir)>>,
    /// Snails that look to the right. But for `Rules::strict` the look is no part of a state,
    /// since a snail turns on the spot for free. It counts in one place: a snail that falls out of the room on an item
    /// crawls one more step by itself, the way it looks. See `turned`.
    pub looks: u64,
    /// The last step used the look of a snail that crawled by itself.
    asked: bool,
    /// Snails to turn before the next try of the last step, see `turned`.
    turns: u64,
    /// What else to do before the next tries of the last step, see `turned`.
    refresh: Refresh,
    /// What was done before the last try.
    done: Refresh,
    /// The critter to move looks the right way already, though it is partly outside.
    may_turn: bool,
}

/// Where the grid has odd cells, a crab that tries in vain to step up makes the game draw it
/// whole. That costs no move.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refresh {
    No,
    /// Draw the grid whole before the step.
    Draw,
    /// Then also let fall what it held, as a turn of a fish or a snail does.
    Settle,
}

impl Rules {
    /// The rules for solutions that the game can play back from the moves it stores.
    pub fn new(level: Arc<Level>) -> Result<Rules, String> {
        Self::make(level, false, false)
    }

    /// The rules for everything a player can do, see `uncounted`.
    pub fn with_uncounted(level: Arc<Level>) -> Result<Rules, String> {
        Self::make(level, true, false)
    }

    /// The rules exactly as the game plays a solution back, see `strict`.
    pub fn strict(level: Arc<Level>) -> Result<Rules, String> {
        Self::make(level, false, true)
    }

    fn make(level: Arc<Level>, uncounted: bool, strict: bool) -> Result<Rules, String> {
        let movable = |o: &Object| !matches!(o.weight, Weight::None | Weight::Static);
        let mut order = level.critters.clone();
        let critters = order.len();
        order.extend(
            (0..level.objects.len())
                .filter(|&i| movable(&level.objects[i]) && level.objects[i].kind != Kind::Critter),
        );
        if order.len() > 62 {
            return Err(format!(
                "{}: {} movable objects, 62 is the limit",
                level.name,
                order.len()
            ));
        }
        let (w, h) = (level.width, level.height);
        let size = order
            .iter()
            .map(|&i| level.objects[i].w.max(level.objects[i].h))
            .max();
        let margin = size.unwrap_or(1).max(reference::MARGIN) + 3;
        let stride = w + 2 * margin;
        let total = (stride * (h + 2 * margin)) as usize;
        let cell = |x: i32, y: i32| (y + margin) * stride + x + margin;
        let within = |x: i32, y: i32, m: i32| (-m..w + m).contains(&x) && (-m..h + m).contains(&y);
        let mut rules = Rules {
            stride,
            margin,
            movers: Vec::new(),
            order: Vec::new(),
            critters,
            stars: Vec::new(),
            walls: vec![0; total],
            exists: vec![false; total],
            inside: vec![false; total],
            deadly: vec![false; total],
            any_deadly: false,
            emitters: Vec::new(),
            cell_x: (0..total)
                .map(|c| (c as i32 % stride - margin) as i16)
                .collect(),
            cell_y: (0..total)
                .map(|c| (c as i32 / stride - margin) as i16)
                .collect(),
            dir_step: Dir::ALL.map(|d| d.dx() + d.dy() * stride),
            fish: 0,
            crabs: 0,
            snails: 0,
            big: 0,
            hard: 0,
            floating: 0,
            neutral: 0,
            normal: 0,
            heavy: 0,
            dangerous: 0,
            turtles: 0,
            goals: 0,
            cap: [0; 6],
            water: level
                .water_level
                .map(|y| (cell(-margin, y), cell(-margin, y + 1))),
            goal_area: vec![false; total],
            plain: false,
            uncounted,
            strict,
            start_looks: 0,
            wall_object: vec![0; total],
            start: State {
                pos: Vec::new(),
                stick: Vec::new(),
                placed: 0,
                stars: 0,
                odd: Vec::new(),
                looks: 0,
            },
            start_outcome: Outcome::Rest,
            level: level.clone(),
        };
        for c in 0..total {
            let (x, y) = (rules.cell_x[c] as i32, rules.cell_y[c] as i32);
            rules.exists[c] = within(x, y, reference::MARGIN);
            rules.inside[c] = within(x, y, 0);
        }
        for &(x, y) in &level.goal_cells {
            rules.goal_area[cell(x, y) as usize] = true;
        }

        // The start of the room, after everything loose has fallen.
        let begin = reference::Room::new(&level);
        rules.start_outcome = begin.outcome();

        for (i, o) in level.objects.iter().enumerate() {
            let b = &begin.body[i];
            let fixed = o.weight == Weight::Static;
            if (o.goal || b.x != o.x || b.y != o.y) && (fixed || o.is_star()) {
                return Err(format!(
                    "{}: object {i} is fixed and a goal or moved",
                    level.name
                ));
            }
            if !b.placed {
                continue;
            }
            if o.is_star() {
                if o.cells.len() != 1 || !o.beams.is_empty() {
                    return Err(format!("{}: star {i} is not a single cell", level.name));
                }
                rules.start.stars |= 1 << rules.stars.len();
                rules.stars.push(Star {
                    cell: cell(b.x, b.y),
                    dangerous: o.dangerous,
                });
            }
            if !fixed {
                continue;
            }
            if o.dangerous {
                rules.any_deadly = true;
                for &(x, y) in &o.cells {
                    for (dx, dy) in [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)] {
                        if within(o.x + x + dx, o.y + y + dy, reference::MARGIN) {
                            rules.deadly[cell(o.x + x + dx, o.y + y + dy) as usize] = true;
                        }
                    }
                }
            }
            for b in &o.beams {
                rules.emitters.push(Emitter {
                    on: None,
                    cell: cell(o.x + b.x, o.y + b.y),
                    step: b.dir.dx() + b.dir.dy() * stride,
                });
            }
        }
        // Everything else in the grid is wall.
        for i in 0..level.objects.len() {
            if level.objects[i].weight == Weight::Static && begin.body[i].placed {
                let edge = |y: i32| level.objects[i].kind == Kind::Wall && !(0..h).contains(&y);
                for (x, y) in begin.cells(i) {
                    if within(x, y, reference::MARGIN) {
                        let c = cell(x, y) as usize;
                        let value = if edge(y) { EDGE } else { WALL };
                        rules.walls[c] = rules.walls[c].max(value);
                        rules.wall_object[c] = i as u16;
                    }
                }
            }
        }

        for (m, &i) in order.iter().enumerate() {
            let (o, b) = (&level.objects[i], &begin.body[i]);
            let bit = 1u64 << m;
            let has = |x: i32, y: i32| o.cells.contains(&(x, y));
            let front = Dir::ALL.map(|d| {
                let next = o.cells.iter().map(|&(x, y)| (x + d.dx(), y + d.dy()));
                next.filter(|&(x, y)| !has(x, y))
                    .map(|(x, y)| x + y * stride)
                    .collect()
            });
            let mut around: Vec<i32> = Dir::ALL
                .iter()
                .flat_map(|d| o.cells.iter().map(|&(x, y)| (x + d.dx(), y + d.dy())))
                .filter(|&(x, y)| !has(x, y))
                .map(|(x, y)| x + y * stride)
                .collect();
            around.sort();
            around.dedup();
            rules.movers.push(Mover {
                object: i,
                species: o.critter,
                weight: o.weight,
                w: o.w,
                h: o.h,
                cells: o.cells.iter().map(|&(x, y)| x + y * stride).collect(),
                front,
                around: around.into(),
                large: o.w.max(o.h) > reference::MARGIN,
            });
            match o.weight {
                Weight::Floating => rules.floating |= bit,
                Weight::Neutral => rules.neutral |= bit,
                Weight::Normal => rules.normal |= bit,
                Weight::Heavy => rules.heavy |= bit,
                _ => {}
            }
            if o.dangerous {
                rules.dangerous |= bit;
            }
            if o.goal {
                rules.goals |= bit;
            }
            if let Some(s) = o.critter {
                let add = |set: &mut u64, yes: bool| *set |= if yes { bit } else { 0 };
                add(&mut rules.fish, s.is_fish());
                add(&mut rules.crabs, s.is_crab());
                add(&mut rules.snails, s == Species::Snail);
                add(&mut rules.big, s.is_big());
                add(&mut rules.hard, s.is_hard());
                add(&mut rules.turtles, s == Species::SeaTurtle);
            }
            for level in 0..rules.cap.len() {
                if o.critter.is_none_or(|s| s.strength() >= level as i32) {
                    rules.cap[level] |= bit;
                }
            }
            for beam in &o.beams {
                rules.emitters.push(Emitter {
                    on: Some(m),
                    cell: beam.x + beam.y * stride,
                    step: beam.dir.dx() + beam.dir.dy() * stride,
                });
            }
            rules
                .start
                .pos
                .push(if b.placed { cell(b.x, b.y) } else { 0 });
            rules.start.stick.push(b.stick);
            rules.start.placed |= if b.placed { bit } else { 0 };
            let snail = o.critter == Some(Species::Snail);
            if snail && b.placed && b.look == Dir::Right {
                rules.start_looks |= bit;
            }
        }
        // Species must match their weights, the masks above rely on it.
        let swimmers = rules
            .movers
            .iter()
            .filter(|m| m.weight == Weight::Swim)
            .count() as u32;
        if rules.fish.count_ones() != swimmers {
            return Err(format!("{}: unexpected weight of a critter", level.name));
        }
        rules.plain = rules.emitters.is_empty()
            && !rules.any_deadly
            && rules.dangerous == 0
            && !rules.stars.iter().any(|s| s.dangerous)
            && rules.level.goal == Goal::Standard;
        if rules.level.max_moves.is_some() && rules.level.goal == Goal::Standard {
            return Err(format!("{}: move limit in an ordinary room", level.name));
        }
        rules.order = (0..rules.movers.len()).collect();
        rules.order.sort_by_key(|&m| rules.movers[m].object);
        if total > u16::MAX as usize {
            return Err(format!("{}: too large", level.name));
        }
        // The start as the game has it: movers may have sunk into each other already.
        rules.start.odd = rules.odd_cells(&rules.start, &begin);
        if strict {
            rules.start.looks = rules.start_looks;
        }
        Ok(rules)
    }

    /// The odd cells of a state with the grid that the literal rules have for it.
    pub fn odd_cells(&self, s: &State, literal: &reference::Room) -> Vec<(u16, u8)> {
        let mut room = Room::new(self);
        room.state.clone_from(s);
        for c in 0..room.grid.len() {
            room.grid[c] = literal
                .at(self.x(c as i32), self.y(c as i32))
                .map_or(0, |o| {
                    let m = self.movers.iter().position(|m| m.object == o);
                    m.map_or(self.walls[c], |m| m as u8 + 1)
                });
        }
        room.state.odd = (0..room.grid.len())
            .filter(|&c| self.walls[c] != 0 && room.grid[c] == 0)
            .map(|c| (c as u16, 0))
            .collect();
        room.survey();
        room.state.odd
    }

    pub fn x(&self, cell: i32) -> i32 {
        self.cell_x[cell as usize] as i32
    }

    pub fn y(&self, cell: i32) -> i32 {
        self.cell_y[cell as usize] as i32
    }

    pub fn cell(&self, x: i32, y: i32) -> i32 {
        (y + self.margin) * self.stride + x + self.margin
    }

    pub fn is_fish(&self, m: usize) -> bool {
        self.fish >> m & 1 != 0
    }

    pub fn is_goal(&self, m: usize) -> bool {
        self.goals >> m & 1 != 0
    }

    pub fn is_dangerous(&self, m: usize) -> bool {
        self.dangerous >> m & 1 != 0
    }

    pub fn has_floating(&self) -> bool {
        self.floating != 0
    }

    /// Only crabs and snails leave the water; a turtle reaches two rows higher.
    pub fn can_enter(&self, m: usize, pos: i32) -> bool {
        match self.water {
            Some((_, below)) if self.is_fish(m) => {
                let reach = if self.turtles >> m & 1 != 0 {
                    2 * self.stride
                } else {
                    0
                };
                pos + reach >= below
            }
            _ => true,
        }
    }

    /// Could mover `m` stand here if there were nothing but walls?
    pub fn fits_walls(&self, m: usize, pos: i32) -> bool {
        self.can_enter(m, pos)
            && self.movers[m]
                .cells
                .iter()
                .all(|&c| self.walls[(pos + c) as usize] == 0)
    }

    /// Can movers come to share cells? Only a crab or a snail holds less than what lies on it weighs,
    /// or pulls a load down with it. What shares a cell can get lost from the grid, and then others
    /// go through it, even if it can never move again.
    pub fn may_share(&self) -> bool {
        self.crabs | self.snails != 0 || !self.start.odd.is_empty()
    }

    pub fn partly_outside(&self, m: usize, pos: i32) -> bool {
        let (x, y) = (self.x(pos), self.y(pos));
        let (w, h) = (self.movers[m].w, self.movers[m].h);
        x < 0 || y < 0 || x + w > self.level.width || y + h > self.level.height
    }

    /// Is a step by (dx, dy) from `pos` one that a critter partly outside makes by itself?
    pub fn leaves(&self, m: usize, pos: i32, dx: i32, dy: i32) -> bool {
        let (x, y) = (self.x(pos), self.y(pos));
        let (w, h) = (self.movers[m].w, self.movers[m].h);
        dx < 0 && x < 0
            || dx > 0 && x + w > self.level.width
            || dy < 0 && y < 0
            || dy > 0 && y + h > self.level.height
    }
}

impl<'a> Room<'a> {
    pub fn new(rules: &'a Rules) -> Room<'a> {
        let state = rules.start.clone();
        let mut room = Room {
            grid: rules.walls.clone(),
            base: state.clone(),
            state,
            dirty: 0,
            falling: 0,
            disturbed: 0,
            action: Action::Idle,
            actor: 0,
            dying: false,
            solved: false,
            swam: false,
            overlap: false,
            waiting: false,
            clash: false,
            shared: false,
            covers: Vec::new(),
            spare: Vec::new(),
            vain: None,
            looks: 0,
            asked: false,
            turns: 0,
            refresh: Refresh::No,
            done: Refresh::No,
            may_turn: false,
            rules,
        };
        room.draw_all(room.state.placed);
        room.redraw_if_odd();
        room.find_waiting();
        room
    }

    /// Make `s` the current state.
    pub fn load(&mut self, s: &State) {
        self.undo();
        let changed = self.difference(s);
        self.erase_all(changed & self.state.placed);
        self.state.clone_from(s);
        self.draw_all(changed & s.placed);
        self.redraw_if_odd();
        self.base.clone_from(s);
        self.vain = None;
        self.find_waiting();
    }

    /// Like `load`, for a state that differs only in the critters (odd cells are the same).
    pub fn load_critters(&mut self, from: &State) {
        self.undo();
        let n = self.rules.critters;
        let all = (1u64 << n) - 1;
        let (pos, stick, placed) = (&from.pos[..n], &from.stick[..n], from.placed & all);
        let mut changed = self.state.placed & all ^ placed;
        for m in 0..n {
            changed |= ((self.state.pos[m] != pos[m]) as u64) << m;
        }
        self.erase_all(changed & self.state.placed);
        let placed = self.state.placed & !all | placed;
        self.vain = None;
        // The base is the same state now, so it changes in the same way.
        for s in [&mut self.state, &mut self.base] {
            s.pos[..n].copy_from_slice(pos);
            s.stick[..n].copy_from_slice(stick);
            s.placed = placed;
            s.looks = from.looks;
        }
        self.draw_all(changed & placed);
        self.redraw_if_odd();
    }

    fn difference(&self, s: &State) -> u64 {
        let mut d = self.state.placed ^ s.placed;
        for (m, (a, b)) in self.state.pos.iter().zip(&s.pos).enumerate() {
            if a != b {
                d |= 1 << m;
            }
        }
        d
    }

    /// Back to the state before the last step.
    pub fn undo(&mut self) {
        let dirty = self.dirty;
        if dirty != 0 || !self.base.odd.is_empty() {
            self.erase_all(dirty & self.state.placed);
            self.state.placed = self.base.placed;
            each!(m in dirty => {
                self.state.pos[m] = self.base.pos[m];
                self.state.stick[m] = self.base.stick[m];
            });
            self.draw_all(dirty & self.state.placed);
            self.state.odd.clone_from(&self.base.odd);
            self.redraw_if_odd();
            self.dirty = 0;
        }
        self.state.stars = self.base.stars;
        self.state.looks = self.base.looks;
        self.shared = false;
    }

    /// Keep the result of the last step as the new base.
    pub fn commit(&mut self) {
        self.dirty = 0;
        self.shared = false;
        self.base.clone_from(&self.state);
        self.vain = None;
        self.find_waiting();
    }

    /// Is there an item outside the room that the next event takes out?
    fn find_waiting(&mut self) {
        self.waiting = false;
        if self.rules.snails != 0 {
            each!(m in self.state.placed => {
                self.waiting |= self.is_outside(m) && self.is_out(m);
            });
        }
    }

    /// Which mover (number + 1) or wall is in each cell; for checks.
    pub fn grid(&self) -> &[u8] {
        &self.grid
    }

    /// Movers changed by the last step.
    pub fn changed(&self) -> u64 {
        self.dirty
    }

    /// Nothing overlaps now, or did before the last step or on the way.
    #[inline]
    pub fn is_plain(&self) -> bool {
        !self.overlap && !self.shared && self.base.odd.is_empty()
    }

    pub fn base(&self) -> &State {
        &self.base
    }

    /// A counted move of a critter. The state is then the result, until `undo` or `commit`.
    /// Where a snail that is not the one to move could have been turned before and that may lead
    /// elsewhere, `turned` gives the other results.
    pub fn step(&mut self, critter: usize, dir: Dir) -> Outcome {
        // A move without effect may have changed the odd cells.
        if !self.base.odd.is_empty() {
            self.undo();
        }
        let looks = self.looks;
        self.asked = false;
        self.turns = 0;
        self.refresh = Refresh::No;
        self.done = Refresh::No;
        if self.rules.strict {
            self.looks = self.base.looks;
            let outcome = self.step_once(critter, dir);
            if outcome != Outcome::Blocked {
                self.state.looks = self.looks & self.state.placed;
            }
            return outcome;
        }
        let outcome = self.step_once(critter, dir);
        // Every step begins with the same looks, or a search could not repeat it.
        self.looks = looks;
        if self.asked {
            self.turns = self.rules.snails & !(1 << critter) & self.base.placed;
        }
        if self.rules.uncounted && !self.base.odd.is_empty() {
            self.refresh = Refresh::Draw;
        }
        outcome
    }

    /// A step of a solution played from the start: afterwards the snails look where the game's
    /// playback has them look, and `looks` is kept for the next step.
    pub fn play(&mut self, critter: usize, dir: Dir) -> Outcome {
        let outcome = self.step(critter, dir);
        if outcome != Outcome::Blocked && self.rules.snails >> critter & 1 != 0 {
            self.looks &= !(1 << critter);
            self.looks |= ((dir == Dir::Right) as u64) << critter;
        }
        outcome
    }

    /// The last step once more, after `undo`, with something free done before it: some other
    /// snails turned on the spot, or a crab that tried to step up in vain. To be called until
    /// there is `None`; hardly any step has such a second result.
    #[inline]
    pub fn turned(&mut self, critter: usize, dir: Dir) -> Option<Outcome> {
        if self.turns != 0 || self.refresh != Refresh::No {
            self.step_again(critter, dir)
        } else {
            None
        }
    }

    /// Calls `f` with every result of a move from here, in the room as it is then, and takes the
    /// move back. For checks; the searches do the same in their own loops.
    pub fn results(&mut self, critter: usize, dir: Dir, mut f: impl FnMut(&Room, Outcome)) {
        let mut tried = Some(self.step(critter, dir));
        while let Some(outcome) = tried {
            f(self, outcome);
            self.undo();
            tried = self.turned(critter, dir);
        }
    }

    #[cold]
    #[inline(never)]
    fn step_again(&mut self, critter: usize, dir: Dir) -> Option<Outcome> {
        loop {
            self.undo();
            let turned = self.turns;
            if turned == 0 {
                // Every way of turning was tried after this refresh, so go on to the next.
                self.done = self.refresh;
                self.refresh = match self.refresh {
                    Refresh::No => return None,
                    Refresh::Draw => Refresh::Settle,
                    Refresh::Settle => Refresh::No,
                };
                self.asked = false;
            }
            // The snail to move looks its way, but what settles before that may set it going too.
            let mut others = self.rules.snails & self.base.placed;
            if self.done != Refresh::Settle {
                others &= !(1 << critter);
            }
            let looks = self.looks;
            self.looks ^= turned;
            let outcome = match self.done {
                Refresh::No => Some(self.step_once(critter, dir)),
                done => self.step_refreshed(critter, dir, done == Refresh::Settle),
            };
            self.looks = looks;
            self.turns = match turned {
                0 if self.asked => others,
                0 => 0,
                _ => (turned - 1) & others,
            };
            if outcome.is_some() {
                return outcome;
            }
        }
    }

    /// A step after a crab's step in vain, `None` if there is no such, or if to `settle` changes
    /// nothing.
    fn step_refreshed(&mut self, critter: usize, dir: Dir, settle: bool) -> Option<Outcome> {
        let vain = match self.vain {
            Some(known) => known,
            None => {
                let found = self.step_in_vain();
                self.undo();
                self.vain = Some(found);
                found
            }
        };
        let Some((crab, side)) = vain else {
            self.refresh = Refresh::No;
            return None;
        };
        // A fish can be turned before the crab's step, when nothing turns it back yet.
        let kept = self.exit(critter) == Some(dir.opposite());
        self.step_once(crab, side);
        if settle {
            let turning = self.rules.fish | self.rules.snails;
            self.falling = 0;
            self.disturbed = 0;
            self.action = Action::Move;
            self.actor = critter;
            self.dying = false;
            self.solved = false;
            if turning & self.base.placed != 0 {
                self.run();
            }
            let same = self.dirty == 0 && self.state.stars == self.base.stars;
            // That it solves the room is left out: it would be a solution that ends without a
            // move.
            if same || self.dying || self.solved {
                self.undo();
                return None;
            }
        }
        let waiting = self.waiting;
        // The room need not be at rest now, so no move is without consequences.
        self.waiting = true;
        self.may_turn = !settle && !kept;
        let outcome = self.step_once(critter, dir);
        self.may_turn = false;
        self.waiting = waiting;
        Some(outcome)
    }

    /// A crab that would step up in vain from here and so make the game draw the grid anew, if
    /// that changes anything.
    fn step_in_vain(&mut self) -> Option<(usize, Dir)> {
        each!(c in self.rules.crabs & self.base.placed => {
            for d in [Dir::Left, Dir::Right] {
                self.step_once(c, d);
                let moved = self.dirty != 0 || self.dying;
                if !moved && self.state.odd != self.base.odd {
                    return Some((c, d));
                }
                self.undo();
            }
        });
        None
    }

    fn step_once(&mut self, critter: usize, dir: Dir) -> Outcome {
        let bit = 1u64 << critter;
        self.swam = false;
        if self.state.placed & bit == 0 {
            return Outcome::Blocked;
        }
        self.falling = 0;
        self.disturbed = 0;
        self.action = Action::Idle;
        self.dying = false;
        self.solved = false;
        let r = self.rules;
        if r.fish & bit != 0 {
            let to = self.state.pos[critter] + r.dir_step[dir as usize];
            if !r.can_enter(critter, to) {
                return Outcome::Blocked;
            }
            if self.front(critter, dir) == 0 && self.is_quiet(critter, to) {
                self.shift(bit, r.dir_step[dir as usize]);
                self.swam = true;
                let mut stars = self.state.stars;
                while stars != 0 {
                    let s = stars.trailing_zeros() as usize;
                    stars &= stars - 1;
                    if self.grid[r.stars[s].cell as usize] as usize == critter + 1 {
                        self.state.stars &= !(1 << s);
                    }
                }
                return Outcome::Rest;
            }
            // Partly outside and not able to leave, it turns back by itself again and again.
            let sideways = matches!(dir, Dir::Left | Dir::Right);
            if sideways && !self.may_turn && self.exit(critter) == Some(dir.opposite()) {
                return Outcome::Blocked;
            }
        }
        if r.snails & bit != 0 {
            match dir {
                Dir::Left => self.looks &= !bit,
                Dir::Right => self.looks |= bit,
                _ => return Outcome::Blocked,
            }
        }
        if !self.attempt(critter, dir) {
            return if self.dying {
                Outcome::Lost
            } else {
                Outcome::Blocked
            };
        }
        self.run();
        if self.dying {
            Outcome::Lost
        } else if self.solved {
            Outcome::Solved
        } else {
            Outcome::Rest
        }
    }

    /// Nothing can happen when fish `m` swims to the free place `to` except taking a star.
    fn is_quiet(&self, m: usize, to: i32) -> bool {
        let r = self.rules;
        // From a place partly outside it may set another one free that is leaving.
        r.plain
            && !self.overlap
            && !self.waiting
            && !r.partly_outside(m, to)
            && !r.partly_outside(m, self.state.pos[m])
            && self.front(m, Dir::Up) & !r.fish & !(WALL_BIT | EDGE_BIT) == 0
            && (r.floating == 0 || self.front(m, Dir::Down) & !r.fish & !(WALL_BIT | EDGE_BIT) == 0)
    }

    // ---- grid ---------------------------------------------------------------------------

    fn erase(&mut self, m: usize) {
        let (pos, mover) = (self.state.pos[m], &self.rules.movers[m]);
        if mover.large {
            for &c in &mover.cells {
                let c = (pos + c) as usize;
                if self.rules.exists[c] {
                    self.grid[c] = 0;
                }
            }
        } else {
            for &c in &mover.cells {
                self.grid[(pos + c) as usize] = 0;
            }
        }
    }

    fn draw(&mut self, m: usize) {
        let (pos, mover) = (self.state.pos[m], &self.rules.movers[m]);
        let mut taken = 0;
        if mover.large {
            for &c in &mover.cells {
                let c = (pos + c) as usize;
                if self.rules.exists[c] {
                    taken |= self.grid[c];
                    self.grid[c] = m as u8 + 1;
                }
            }
        } else {
            for &c in &mover.cells {
                let c = (pos + c) as usize;
                taken |= self.grid[c];
                self.grid[c] = m as u8 + 1;
            }
        }
        self.clash |= taken != 0;
    }

    fn erase_all(&mut self, set: u64) {
        each!(m in set => { self.erase(m); });
    }

    fn draw_all(&mut self, set: u64) {
        each!(m in set => { self.draw(m); });
    }

    /// Draw the grid whole, in the game's order.
    #[cold]
    #[inline(never)]
    fn redraw(&mut self) {
        let r = self.rules;
        self.grid.copy_from_slice(&r.walls);
        for &m in &r.order {
            if self.state.placed >> m & 1 == 0 {
                continue;
            }
            let (pos, mover) = (self.state.pos[m], &r.movers[m]);
            for &c in &mover.cells {
                let c = (pos + c) as usize;
                let hidden = r.walls[c] != 0 && r.wall_object[c] as usize > mover.object;
                if r.exists[c] && !hidden {
                    self.grid[c] = m as u8 + 1;
                }
            }
        }
    }

    /// After movers were put where the state has them: with `odd` cells the order in which that
    /// was done must not matter.
    #[inline]
    fn redraw_if_odd(&mut self) {
        if self.clash || self.overlap || !self.state.odd.is_empty() {
            self.redraw();
            for &(c, v) in &self.state.odd {
                self.grid[c as usize] = v;
            }
            self.clash = false;
            self.overlap = !self.state.odd.is_empty();
        }
    }

    /// Movers `set` were just drawn over others: the last one in the game's order wins.
    #[cold]
    #[inline(never)]
    fn draw_again(&mut self, set: u64) {
        for k in 0..self.rules.order.len() {
            let m = self.rules.order[k];
            if set >> m & 1 != 0 {
                self.draw(m);
            }
        }
        self.clash = false;
    }

    /// Find the odd cells of the grid as it is. They are cells of movers, or were odd before.
    #[cold]
    #[inline(never)]
    fn survey(&mut self) {
        let r = self.rules;
        self.covers.resize(self.grid.len(), 0);
        let placed = self.state.placed;
        each!(m in placed => {
            for &c in &r.movers[m].cells {
                let c = (self.state.pos[m] + c) as usize;
                self.covers[c] += r.exists[c] as u8;
            }
        });
        let mut odd = std::mem::take(&mut self.spare);
        odd.clear();
        let (covers, grid) = (&mut self.covers, &self.grid);
        // Each cell once: its count is taken away.
        each!(m in placed => {
            for &c in &r.movers[m].cells {
                let c = (self.state.pos[m] + c) as usize;
                let n = std::mem::take(&mut covers[c]);
                let wall = r.walls[c] != 0;
                if n > 1 || n == 1 && (wall || grid[c] == 0) {
                    odd.push((c as u16, grid[c]));
                }
            }
        });
        // Holes in a wall that nothing covers any more.
        let hole = |&&(c, _): &&(u16, u8)| r.walls[c as usize] != 0 && grid[c as usize] == 0;
        for &(c, _) in self.state.odd.iter().filter(hole) {
            if odd.iter().all(|o| o.0 != c) {
                odd.push((c, 0));
            }
        }
        odd.sort_unstable();
        self.overlap = !odd.is_empty();
        self.shared |= self.overlap;
        self.spare = std::mem::replace(&mut self.state.odd, odd);
    }

    #[inline]
    fn refreshed(&mut self) {
        if self.clash || self.overlap {
            self.redraw();
            self.clash = false;
            self.survey();
        }
    }

    fn shift(&mut self, set: u64, step: i32) {
        self.dirty |= set;
        self.erase_all(set);
        each!(m in set => { self.state.pos[m] += step; });
        self.draw_all(set);
        if self.clash || self.overlap {
            self.draw_again(set);
            self.survey();
        }
    }

    /// Everything that touches mover `m` in direction `d`.
    #[inline]
    fn front(&self, m: usize, d: Dir) -> u64 {
        match self.overlap {
            false => self.front_apart(m, d),
            true => self.front_shared(m, d),
        }
    }

    /// The same where no movers overlap.
    #[inline]
    fn front_apart(&self, m: usize, d: Dir) -> u64 {
        let r = self.rules;
        let pos = self.state.pos[m];
        let cells = r.movers[m].front[d as usize].iter();
        cells.fold(0, |set, &c| {
            set | BIT[self.grid[(pos + c) as usize] as usize]
        })
    }

    /// The same where movers overlap: what has sunk into the shape counts too, as in the game.
    #[cold]
    #[inline(never)]
    fn front_shared(&self, m: usize, d: Dir) -> u64 {
        let next = self.state.pos[m] + self.rules.dir_step[d as usize];
        let cells = self.rules.movers[m].cells.iter();
        let all = cells.fold(0, |set, &c| {
            set | BIT[self.grid[(next + c) as usize] as usize]
        });
        all & !(1 << m)
    }

    /// What each loose mover rests on where movers overlap. The game looks from below: mover
    /// `m` rests on `i` if it owns a cell next to any cell of `i`, no matter who owns that.
    #[cold]
    #[inline(never)]
    fn under_shared(&self, d: Dir, loose: u64, under: &mut [u64; 64]) {
        let r = self.rules;
        let step = r.dir_step[d as usize];
        // A wall looks from all its cells, also where something has sunk into it.
        each!(m in loose => {
            let pos = self.state.pos[m];
            under[m] = 0;
            for &c in &r.movers[m].cells {
                if self.grid[(pos + c) as usize] as usize == m + 1 {
                    under[m] |= BIT[r.walls[(pos + c + step) as usize] as usize] & WALL_BIT;
                }
            }
        });
        each!(i in self.state.placed => {
            let on = self.front_shared(i, d.opposite());
            each!(m in on & loose => { under[m] |= 1 << i; });
        });
    }

    /// What a snail sticks to, as a mask; another critter does not count.
    fn base_of(&self, snail: usize) -> u64 {
        let r = self.rules;
        let c = self.state.pos[snail] + r.dir_step[self.state.stick[snail] as usize];
        let critters = (1u64 << r.critters) - 1;
        match BIT[self.grid[c as usize] as usize] & !critters {
            EDGE_BIT => WALL_BIT,
            b => b,
        }
    }

    /// Snails on mover `m` and what `m` sticks to if it is a snail.
    fn glued(&self, m: usize) -> u64 {
        let r = self.rules;
        let snails = r.snails & self.state.placed;
        if snails == 0 {
            return 0;
        }
        let mut out = 0;
        each!(s in snails => {
            let base = self.base_of(s);
            if s == m {
                out |= base;
            } else if base >> m & 1 != 0 {
                out |= 1 << s;
            }
        });
        out
    }

    fn fits(&self, m: usize, pos: i32) -> bool {
        let r = self.rules;
        r.can_enter(m, pos)
            && r.movers[m].cells.iter().all(|&c| {
                let v = self.grid[(pos + c) as usize];
                v == 0 || v as usize == m + 1
            })
    }

    // ---- moves --------------------------------------------------------------------------

    /// Everything that moves along when critter `m` goes in direction `d`; 0 if it cannot.
    fn push(&self, m: usize, d: Dir, stepping: bool) -> u64 {
        let r = self.rules;
        let force = r.movers[m].species.unwrap().push();
        let mut allowed = r.neutral;
        if force >= 1 {
            allowed |= r.normal | r.floating;
        }
        if force >= 2 {
            allowed |= r.heavy;
        }
        let mut moved = 1u64 << m;
        let mut todo = moved;
        while todo != 0 {
            let i = todo.trailing_zeros() as usize;
            todo &= todo - 1;
            let new = (self.front(i, d) | self.glued(i)) & !moved;
            if new & !allowed != 0 {
                return 0;
            }
            moved |= new;
            todo |= new;
        }
        if r.crabs >> m & 1 != 0 {
            let (w, h) = (r.movers[m].w, r.movers[m].h + stepping as i32);
            let under = self.state.pos[m] + h * r.stride;
            let ground =
                (0..w).any(|k| BIT[self.grid[(under + k) as usize] as usize] & !moved != 0);
            if !ground {
                return 0;
            }
        }
        moved
    }

    fn execute(&mut self, moved: u64, d: Dir, action: Action, actor: usize) {
        let r = self.rules;
        self.shift(moved, r.dir_step[d as usize]);
        self.disturbed |= moved;
        if action != Action::Fall {
            self.disturbed &= !(1 << actor);
        }
        self.action = action;
        self.actor = actor;
    }

    fn attempt(&mut self, m: usize, d: Dir) -> bool {
        let r = self.rules;
        match r.movers[m].species.unwrap() {
            s if s.is_fish() => self.swim(m, d),
            s if s.is_crab() => matches!(d, Dir::Left | Dir::Right) && self.crab(m, d),
            // A snail crawls the way it looks, wherever it is told to go.
            _ => self.crawl(m),
        }
    }

    fn swim(&mut self, m: usize, d: Dir) -> bool {
        let r = self.rules;
        if !r.can_enter(m, self.state.pos[m] + r.dir_step[d as usize]) {
            return false;
        }
        let moved = self.push(m, d, false);
        if moved == 0 {
            return false;
        }
        self.execute(moved, d, Action::Move, m);
        if matches!(d, Dir::Up | Dir::Down) {
            self.falling = 0;
            let carried = self.gravity(d);
            if carried != 0 {
                self.execute(carried, d, Action::Fall, m);
                self.action = Action::Move;
            }
        }
        true
    }

    fn crab(&mut self, m: usize, d: Dir) -> bool {
        let r = self.rules;
        let (w, h) = (r.movers[m].w, r.movers[m].h);
        let moved = self.push(m, d, false);
        if moved != 0 {
            self.execute(moved, d, Action::Move, m);
            let under = self.state.pos[m] + h * r.stride;
            let empty = |row: i32| (0..w).all(|k| self.grid[(under + row + k) as usize] == 0);
            if empty(0) && !empty(r.stride) {
                self.action = Action::StepDown;
            }
            return true;
        }
        let moved = self.push(m, Dir::Up, false);
        if moved == 0 {
            return false;
        }
        let side = if d == Dir::Left { -1 } else { w };
        let obstacle = self.state.pos[m] + (h - 1) * r.stride + side;
        if BIT[self.grid[obstacle as usize] as usize] & !moved == 0 {
            return false;
        }
        let before = self.dirty;
        let mut from = [0; 64];
        let n = self.state.pos.len();
        from[..n].copy_from_slice(&self.state.pos);
        self.execute(moved, Dir::Up, Action::StepUp(d), m);
        if moved != 1 << m {
            let lifted = self.gravity(Dir::Up);
            if lifted != 0 {
                self.execute(lifted, Dir::Up, Action::StepUp(d), m);
            }
        }
        if self.push(m, d, true) != 0 {
            return true;
        }
        // Nothing leaves the grid in between, so putting everything back is enough. The game
        // also forgets what disturbed any object before.
        let touched = self.dirty & self.state.placed;
        self.erase_all(touched);
        each!(i in touched => { self.state.pos[i] = from[i]; });
        self.draw_all(touched);
        // The game draws the whole grid now.
        self.refreshed();
        self.dirty = before;
        self.disturbed = 0;
        self.action = Action::Idle;
        false
    }

    fn crawl(&mut self, m: usize) -> bool {
        let r = self.rules;
        if self.base_of(m) == 0 {
            return false;
        }
        let (pos, stick) = (self.state.pos[m], self.state.stick[m]);
        let look = match self.looks >> m & 1 {
            0 => Dir::Left,
            _ => Dir::Right,
        };
        let f = snail_forward(look, stick);
        let a = pos + r.dir_step[f as usize];
        let b = a + r.dir_step[stick as usize];
        let critters = (1u64 << r.critters) - 1;
        let (at_a, at_b) = (
            BIT[self.grid[a as usize] as usize],
            BIT[self.grid[b as usize] as usize],
        );
        if at_a & critters != 0 || at_a == 0 && at_b & critters != 0 {
            return false;
        }
        self.dirty |= 1 << m;
        self.disturbed &= !(1 << m);
        self.actor = m;
        self.action = Action::Move;
        if at_a != 0 {
            self.state.stick[m] = f;
            return true;
        }
        self.erase(m);
        if at_b != 0 {
            self.state.pos[m] = a;
        } else {
            self.state.pos[m] = b;
            self.state.stick[m] = f.opposite();
            self.action = Action::OuterCorner(a);
        }
        self.draw(m);
        // Unlike other moves, this one makes the game draw the whole grid.
        self.refreshed();
        true
    }

    // ---- gravity ------------------------------------------------------------------------

    /// Splits the loose movers by their pull: fills `fall[f]` with those pulled in direction
    /// `d` with force f, and `hold[f]` with those that resist it with force f.
    fn pulls(&self, d: Dir, fall: &mut [u64; 5], hold: &mut [u64; 5]) {
        let r = self.rules;
        let placed = self.state.placed;
        let down = d == Dir::Down;
        let (mut above, mut line) = (0u64, 0u64);
        if let Some((row, below)) = r.water {
            each!(m in placed & !r.fish & !r.heavy => {
                let p = self.state.pos[m];
                if p < row {
                    above |= 1 << m;
                } else if p < below {
                    line |= 1 << m;
                }
            });
        }
        let wet = !above;
        let (with, against) = if down { (fall, hold) } else { (hold, fall) };
        // `with`: pulled down.
        with[1] |= r.neutral & above & placed;
        with[2] |= r.normal & wet & placed;
        with[3] |= (r.normal | r.floating) & above & placed;
        with[4] |= r.heavy & placed;
        against[2] |= r.floating & wet & !line & placed;
        // On the water line ice neither rises nor falls.
        if down {
            against[2] |= r.floating & line & placed;
        } else {
            with[2] |= r.floating & line & placed;
        }
    }

    /// The movers that fall in direction `d`, 0 if none does. Sets `dying` (and returns 0) if
    /// the fall kills somebody.
    fn gravity(&mut self, d: Dir) -> u64 {
        let r = self.rules;
        let placed = self.state.placed;
        let mut fall = [0u64; 5];
        let mut hold = [0u64; 5];
        self.pulls(d, &mut fall, &mut hold);
        let pulled = fall[1] | fall[2] | fall[3] | fall[4];
        if pulled == 0 {
            return 0;
        }
        // What each loose mover rests on.
        let loose = placed & !r.fish;
        let mut under = [0u64; 64];
        if self.overlap {
            self.under_shared(d, loose, &mut under);
        } else {
            each!(m in loose => { under[m] = self.front_apart(m, d); });
        }
        each!(s in r.snails & placed => {
            let base = self.base_of(s);
            under[s] |= base;
            each!(b in base & !WALL_BIT => { under[b] |= 1 << s; });
        });

        // Movers held with at least the given strength.
        // `from`: some that are known to be, like all that are held with more strength.
        let held = |strength: usize, with_fish: bool, from: u64| -> u64 {
            let mut set = WALL_BIT | from;
            for h in &hold[strength.min(5)..] {
                set |= h;
            }
            if with_fish {
                set |= r.fish & placed & r.cap[strength];
            } else {
                set |= r.turtles & placed & r.cap[strength];
            }
            loop {
                let pass = set & (r.cap[strength] | WALL_BIT);
                let before = set;
                each!(m in loose & !set => {
                    if under[m] & pass != 0 {
                        set |= 1 << m;
                    }
                });
                if set == before {
                    return set;
                }
            }
        };
        let mut moved = 0;
        let (mut firmly, mut barely) = (0, 0);
        for (force, &set) in fall.iter().enumerate().skip(1).rev() {
            if set & !self.falling != 0 {
                firmly = held(force, true, firmly);
                moved |= set & !self.falling & !firmly;
            }
            if set & self.falling != 0 {
                barely = held(force, false, barely);
                moved |= set & self.falling & !barely;
            }
        }
        if moved == 0 {
            return 0;
        }

        let firm = held(5, true, 0);
        let mut todo = moved;
        while todo != 0 {
            let m = todo.trailing_zeros() as usize;
            todo &= todo - 1;
            let hit = match self.overlap {
                false => under[m],
                true => self.front(m, d) | self.glued(m),
            };
            let new = hit & loose & !moved & !firm;
            moved |= new;
            todo |= new;
        }

        if self.crushes(moved, &under) {
            self.dying = true;
            return 0;
        }
        self.falling |= moved;
        moved
    }

    /// Items of `s` that would fall or rise if there were no critters. The room is left with
    /// the items only.
    pub(crate) fn unsupported(&mut self, s: &State) -> u64 {
        let mut items = s.clone();
        items.placed &= !((1u64 << self.rules.critters) - 1);
        items.odd.clear();
        self.load(&items);
        self.falling = 0;
        let down = self.gravity(Dir::Down);
        self.falling = 0;
        let up = if self.rules.floating == 0 {
            0
        } else {
            self.gravity(Dir::Up)
        };
        self.falling = 0;
        down | up
    }

    /// Does the fall of `moved` kill a critter?
    fn crushes(&self, moved: u64, under: &[u64; 64]) -> bool {
        let r = self.rules;
        let placed = self.state.placed;
        let critters = placed & ((1u64 << r.critters) - 1);
        let loose = placed & !r.fish;
        // Everything that rests on a critter, also through crabs.
        let above = |c: usize| -> u64 {
            let mut set = 1u64 << c;
            let mut pass = set;
            loop {
                let before = set;
                each!(m in loose & !set => {
                    if under[m] & pass != 0 {
                        set |= 1 << m;
                    }
                });
                if set == before {
                    return set;
                }
                pass = set & !r.snails | 1 << c;
            }
        };
        each!(c in critters & !moved => {
            let bit = 1u64 << c;
            if r.big & bit == 0 {
                let on = above(c);
                if on & moved != 0 {
                    return true;
                }
            } else {
                let small_crabs = moved & r.crabs & !r.big;
                if r.hard & bit != 0 {
                    if small_crabs != 0 && above(c) & small_crabs != 0 {
                        return true;
                    }
                } else {
                    let on = above(c);
                    let hit = on & moved & self.falling != 0;
                    if hit || on & small_crabs != 0 {
                        return true;
                    }
                }
            }
        });
        false
    }

    // ---- end of an action ---------------------------------------------------------------

    fn run(&mut self) {
        let r = self.rules;
        for _ in 0..reference::ENDLESS {
            if self.action == Action::Idle {
                self.auto_exit();
                if self.action == Action::Idle {
                    self.find_waiting();
                    let turning = self.state.placed & (r.fish | r.snails);
                    if !self.waiting || turning == 0 || r.strict {
                        return;
                    }
                    // A free turn takes it out.
                    self.action = Action::Move;
                }
            }
            if self.dying || !self.event() {
                return;
            }
        }
        self.dying |= !self.solved;
    }

    fn event(&mut self) -> bool {
        let r = self.rules;
        if r.level.goal == Goal::Move && self.disturbed & r.goals & self.state.placed != 0 {
            self.solved = true;
        }
        self.collect_stars();
        if self.somebody_dies() {
            self.dying = true;
            return false;
        }
        let mut outside = 0u64;
        each!(m in self.state.placed => { outside |= (self.is_outside(m) as u64) << m; });
        if outside != 0 {
            self.take_out(outside);
        }
        self.solved |= self.goal_reached();

        if let Action::StepUp(d) = self.action
            && self.state.placed >> self.actor & 1 != 0
        {
            let moved = self.push(self.actor, d, true);
            if moved == 0 {
                self.dying |= !self.solved;
                return false;
            }
            self.execute(moved, d, Action::Move, self.actor);
        } else {
            if self.action != Action::Fall {
                self.falling = 0;
            }
            let actor = self.actor;
            if self.action == Action::StepDown && self.fits(actor, self.state.pos[actor] + r.stride)
            {
                let moved = self.gravity(Dir::Down);
                if moved != 0 {
                    self.execute(moved, Dir::Down, Action::Fall, actor);
                    self.disturbed &= !(1 << actor);
                    self.action = Action::Move;
                    self.falling = 0;
                    return true;
                }
            }
            let down = if self.dying {
                0
            } else {
                self.gravity(Dir::Down)
            };
            if down != 0 {
                self.execute(down, Dir::Down, Action::Fall, actor);
            }
            let up = if self.dying || r.floating == 0 {
                0
            } else {
                self.gravity(Dir::Up)
            };
            if up != 0 {
                self.execute(up, Dir::Up, Action::Fall, actor);
            }
            if self.dying {
                return false;
            }
            if down | up == 0 {
                self.action = Action::Idle;
            }
        }
        self.auto_exit();
        !self.dying
    }

    fn collect_stars(&mut self) {
        let r = self.rules;
        let mut stars = self.state.stars;
        while stars != 0 {
            let s = stars.trailing_zeros() as usize;
            stars &= stars - 1;
            let cell = r.stars[s].cell;
            let at = self.grid[cell as usize] as usize;
            if at != 0 && at <= r.critters || self.action == Action::OuterCorner(cell) {
                self.state.stars &= !(1 << s);
            }
        }
    }

    /// Beams and dangerous objects.
    fn somebody_dies(&self) -> bool {
        let r = self.rules;
        let critters = (1u64 << r.critters) - 1;
        let mortal = critters & !r.turtles;
        for e in &r.emitters {
            let mut c = e.cell + e.step;
            if let Some(m) = e.on {
                if self.state.placed >> m & 1 == 0 {
                    continue;
                }
                c += self.state.pos[m];
            }
            while r.inside[c as usize] {
                let at = self.grid[c as usize];
                if at != 0 {
                    if BIT[at as usize] & mortal != 0 {
                        return true;
                    }
                    break;
                }
                c += e.step;
            }
        }
        if r.any_deadly {
            each!(m in mortal & self.state.placed => {
                let pos = self.state.pos[m];
                let own = |c: usize| self.grid[c] as usize == m + 1;
                let mut cells = r.movers[m].cells.iter().map(|&c| (pos + c) as usize);
                if cells.any(|c| r.deadly[c] && own(c)) {
                    return true;
                }
            });
        }
        each!(m in r.dangerous & self.state.placed => {
            let pos = self.state.pos[m];
            // What has sunk into it is in its cells, not around them.
            let own: &[i32] = if self.overlap { &r.movers[m].cells } else { &[] };
            let near = r.movers[m].around.iter().chain(own);
            if near.fold(0, |s, &c| s | BIT[self.grid[(pos + c) as usize] as usize]) & mortal != 0 {
                return true;
            }
        });
        for (s, star) in r.stars.iter().enumerate() {
            if star.dangerous && self.state.stars >> s & 1 != 0 {
                let near = r.dir_step.iter().chain(&[0]);
                if near.fold(0, |s, &d| {
                    s | BIT[self.grid[(star.cell + d) as usize] as usize]
                }) & mortal
                    != 0
                {
                    return true;
                }
            }
        }
        false
    }

    /// Removes those of `outside` that no snail holds. The game looks at one after another in its
    /// own order: an item stays if the snail on it goes only after it was looked at.
    #[cold]
    #[inline(never)]
    fn take_out(&mut self, outside: u64) {
        for k in 0..self.rules.order.len() {
            let m = self.rules.order[k];
            if outside >> m & 1 != 0 && self.is_out(m) {
                self.erase(m);
                self.state.placed &= !(1 << m);
                self.dirty |= 1 << m;
                if self.overlap {
                    self.survey();
                }
            }
        }
    }

    #[inline]
    fn is_outside(&self, m: usize) -> bool {
        let r = self.rules;
        let (x, y) = (r.x(self.state.pos[m]), r.y(self.state.pos[m]));
        let mover = &r.movers[m];
        x + mover.w < 1 || x >= r.level.width || y + mover.h < 1 || y >= r.level.height
    }

    /// Outside with all that sticks to it.
    fn is_out(&self, m: usize) -> bool {
        let r = self.rules;
        let pos = self.state.pos[m];
        let (mut x0, mut y0) = (r.x(pos), r.y(pos));
        let (mut x1, mut y1) = (x0 + r.movers[m].w, y0 + r.movers[m].h);
        let (w, h) = (r.level.width, r.level.height);
        each!(s in r.snails & self.state.placed => {
            if self.base_of(s) >> m & 1 != 0 {
                let p = self.state.pos[s];
                x0 = x0.min(r.x(p));
                y0 = y0.min(r.y(p));
                x1 = x1.max(r.x(p) + 1);
                y1 = y1.max(r.y(p) + 1);
            }
        });
        x1 < 1 || x0 >= w || y1 < 1 || y0 >= h
    }

    fn goal_reached(&self) -> bool {
        let r = self.rules;
        match r.level.goal {
            Goal::Standard => self.state.placed & ((1u64 << r.critters) - 1) == 0,
            Goal::GetOut => self.state.placed & r.goals == 0,
            Goal::Move => false,
            Goal::GetOnPlace => {
                // What has left the room is not there; its last place is no longer known.
                if r.goals & !self.state.placed != 0 {
                    return false;
                }
                each!(m in r.goals => {
                    let pos = self.state.pos[m];
                    if !r.movers[m].cells.iter().all(|&c| r.goal_area[(pos + c) as usize]) {
                        return false;
                    }
                });
                true
            }
        }
    }

    /// The way in which critter `m`, if it is partly outside, tries to leave by itself.
    fn exit(&self, m: usize) -> Option<Dir> {
        let r = self.rules;
        let pos = self.state.pos[m];
        if !r.partly_outside(m, pos) {
            return None;
        }
        let (x, y) = (r.x(pos), r.y(pos));
        let (w, h) = (r.movers[m].w, r.movers[m].h);
        let (right, bottom) = (r.level.width, r.level.height);
        if x < 0 && self.fits(m, pos - x - w) {
            Some(Dir::Left)
        } else if x + w > right && self.fits(m, pos - x + right) {
            Some(Dir::Right)
        } else if y < 0 && self.fits(m, pos - (y + h) * r.stride) {
            Some(Dir::Up)
        } else if y + h > bottom && self.fits(m, pos + (bottom - y) * r.stride) {
            Some(Dir::Down)
        } else {
            None
        }
    }

    fn auto_exit(&mut self) {
        let r = self.rules;
        let critters = (1u64 << r.critters) - 1;
        each!(m in critters & self.state.placed => {
            let Some(dir) = self.exit(m) else {
                continue;
            };
            if r.snails >> m & 1 != 0 && self.base_of(m) != 0 {
                self.asked = true;
            }
            self.attempt(m, dir);
        });
    }
}
