//! The rules of `reference` on bit masks, for search. Both must agree on every move of every
//! room (tests/differential.rs); a rule is changed there first.
//!
//! Objects that can never move (walls and static items) are merged into the grid as `WALL`.
//! The others are the room's *movers*: critters first, in the game's numbering, then items.
//! A set of movers is a u64; bit 63 stands for the wall.
//!
//! Two simplifications, both checked by replaying every solution in `reference`:
//! - Turning is free, so the direction a critter looks in is not kept. (It can only delay a
//!   critter that leaves by itself while something else falls.)
//! - `falling` marks left over from the last move are dropped. The player can always do that
//!   by turning a fish, and they never help.

use crate::level::*;
use crate::reference;
pub use crate::reference::Outcome;
use std::sync::Arc;

const WALL: u8 = 64;
const WALL_BIT: u64 = 1 << 63;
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
    pub start: State,
    pub start_outcome: Outcome,
    /// Movers in the order the game draws its grid (object order): where two overlap, the
    /// later one owns the cell.
    order: Vec<usize>,
}

/// A room at rest.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct State {
    /// Anchor cell per mover.
    pub pos: Vec<i32>,
    /// Snails only.
    pub stick: Vec<Dir>,
    pub placed: u64,
    /// Stars not collected yet.
    pub stars: u64,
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
    /// Some movers overlap in the state drawn: the game lets a falling load end up in cells of
    /// a critter. Every change of the grid then draws it whole, as the game does.
    overlap: bool,
    /// A mover was just drawn over a cell of another one.
    clash: bool,
}

impl Rules {
    pub fn new(level: Arc<Level>) -> Result<Rules, String> {
        let movable = |o: &Object| !matches!(o.weight, Weight::None | Weight::Static);
        let mut order = level.critters.clone();
        let critters = order.len();
        order.extend(
            (0..level.objects.len())
                .filter(|&i| movable(&level.objects[i]) && level.objects[i].kind != Kind::Critter),
        );
        if order.len() > 63 {
            return Err(format!(
                "{}: {} movable objects, 63 is the limit",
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
            start: State {
                pos: Vec::new(),
                stick: Vec::new(),
                placed: 0,
                stars: 0,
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
        // Everything in the grid that is no mover is wall.
        for y in -reference::MARGIN..h + reference::MARGIN {
            for x in -reference::MARGIN..w + reference::MARGIN {
                if begin.at(x, y).is_some_and(|o| !order.contains(&o)) {
                    rules.walls[cell(x, y) as usize] = WALL;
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
        Ok(rules)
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

    pub fn partly_outside(&self, m: usize, pos: i32) -> bool {
        let (x, y) = (self.x(pos), self.y(pos));
        let (w, h) = (self.movers[m].w, self.movers[m].h);
        x < 0 || y < 0 || x + w > self.level.width || y + h > self.level.height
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
            clash: false,
            rules,
        };
        room.draw_all(room.state.placed);
        room.settle();
        room
    }

    /// Make `s` the current state.
    pub fn load(&mut self, s: &State) {
        self.undo();
        let changed = self.difference(s);
        self.erase_all(changed & self.state.placed);
        self.state.clone_from(s);
        self.draw_all(changed & s.placed);
        self.settle();
        self.base.clone_from(s);
    }

    /// Like `load`, for a state that differs only in the critters.
    pub fn load_critters(&mut self, pos: &[i32], stick: &[Dir], placed: u64) {
        self.undo();
        let n = self.rules.critters;
        let all = (1u64 << n) - 1;
        let mut changed = self.state.placed & all ^ placed;
        for m in 0..n {
            changed |= ((self.state.pos[m] != pos[m]) as u64) << m;
        }
        self.erase_all(changed & self.state.placed);
        let placed = self.state.placed & !all | placed;
        // The base is the same state now, so it changes in the same way.
        for s in [&mut self.state, &mut self.base] {
            s.pos[..n].copy_from_slice(pos);
            s.stick[..n].copy_from_slice(stick);
            s.placed = placed;
        }
        self.draw_all(changed & placed);
        self.settle();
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
        if dirty != 0 {
            self.erase_all(dirty & self.state.placed);
            self.state.placed = self.base.placed;
            each!(m in dirty => {
                self.state.pos[m] = self.base.pos[m];
                self.state.stick[m] = self.base.stick[m];
            });
            self.draw_all(dirty & self.state.placed);
            self.settle();
            self.dirty = 0;
        }
        self.state.stars = self.base.stars;
    }

    /// Keep the result of the last step as the new base.
    pub fn commit(&mut self) {
        self.dirty = 0;
        self.base.clone_from(&self.state);
    }

    /// Which mover (number + 1) or wall is in each cell; for checks.
    pub fn grid(&self) -> &[u8] {
        &self.grid
    }

    /// Movers changed by the last step.
    pub fn changed(&self) -> u64 {
        self.dirty
    }

    pub fn base(&self) -> &State {
        &self.base
    }

    /// A counted move of a critter. The state is then the result, until `undo` or `commit`.
    pub fn step(&mut self, critter: usize, dir: Dir) -> Outcome {
        debug_assert!(self.dirty == 0);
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
        r.plain
            && !r.partly_outside(m, to)
            && self.front(m, Dir::Up) & !r.fish & !WALL_BIT == 0
            && (r.floating == 0 || self.front(m, Dir::Down) & !r.fish & !WALL_BIT == 0)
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

    /// After a change of the grid: if movers overlap now or did before, the cells they share
    /// may have the wrong owner or none, so the grid is drawn whole, in the game's order.
    fn settle(&mut self) {
        if !(self.clash || self.overlap) {
            return;
        }
        self.grid.copy_from_slice(&self.rules.walls);
        self.clash = false;
        for k in 0..self.rules.order.len() {
            let m = self.rules.order[k];
            if self.state.placed >> m & 1 != 0 {
                self.draw(m);
            }
        }
        self.overlap = self.clash;
        self.clash = false;
    }

    fn shift(&mut self, set: u64, step: i32) {
        self.dirty |= set;
        self.erase_all(set);
        each!(m in set => { self.state.pos[m] += step; });
        self.draw_all(set);
        self.settle();
    }

    /// Everything that touches mover `m` in direction `d`.
    #[inline]
    fn front(&self, m: usize, d: Dir) -> u64 {
        let r = self.rules;
        let pos = self.state.pos[m];
        let cells = r.movers[m].front[d as usize].iter();
        cells.fold(0, |set, &c| {
            set | BIT[self.grid[(pos + c) as usize] as usize]
        })
    }

    /// What a snail sticks to, as a mask; another critter does not count.
    fn base_of(&self, snail: usize) -> u64 {
        let r = self.rules;
        let c = self.state.pos[snail] + r.dir_step[self.state.stick[snail] as usize];
        let b = BIT[self.grid[c as usize] as usize];
        let critters = (1u64 << r.critters) - 1;
        b & !critters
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
            _ => matches!(d, Dir::Left | Dir::Right) && self.crawl(m, d),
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
        let from = self.state.pos.clone();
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
        self.settle();
        self.dirty = before;
        self.disturbed = 0;
        self.action = Action::Idle;
        false
    }

    fn crawl(&mut self, m: usize, look: Dir) -> bool {
        let r = self.rules;
        if self.base_of(m) == 0 {
            return false;
        }
        let (pos, stick) = (self.state.pos[m], self.state.stick[m]);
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
        self.settle();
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
        each!(m in loose => { under[m] = self.front(m, d); });
        each!(s in r.snails & placed => {
            let base = self.base_of(s);
            under[s] |= base;
            each!(b in base & !WALL_BIT => { under[b] |= 1 << s; });
        });

        // Movers held with at least the given strength.
        let held = |strength: usize, with_fish: bool| -> u64 {
            let mut set = WALL_BIT;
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
        for (force, &set) in fall.iter().enumerate().skip(1) {
            if set & !self.falling != 0 {
                moved |= set & !self.falling & !held(force, true);
            }
            if set & self.falling != 0 {
                moved |= set & self.falling & !held(force, false);
            }
        }
        if moved == 0 {
            return 0;
        }

        let firm = held(5, true);
        let mut todo = moved;
        while todo != 0 {
            let m = todo.trailing_zeros() as usize;
            todo &= todo - 1;
            let new = under[m] & loose & !moved & !firm;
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
        for _ in 0..100_000 {
            if self.action == Action::Idle {
                self.auto_exit();
                if self.action == Action::Idle {
                    return;
                }
            }
            if self.dying || !self.event() {
                return;
            }
        }
        panic!("{}: the room does not come to rest", r.level.name);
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
        each!(m in self.state.placed => {
            if self.is_out(m) {
                self.erase(m);
                self.state.placed &= !(1 << m);
                self.dirty |= 1 << m;
            }
        });
        self.settle();
        self.solved |= self.goal_reached();

        if let Action::StepUp(d) = self.action
            && self.state.placed >> self.actor & 1 != 0
        {
            let moved = self.push(self.actor, d, true);
            assert!(
                moved != 0,
                "{}: a crab got stuck in the middle of a step",
                r.level.name
            );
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
                if r.movers[m].cells.iter().any(|&c| r.deadly[(pos + c) as usize]) {
                    return true;
                }
            });
        }
        each!(m in r.dangerous & self.state.placed => {
            let pos = self.state.pos[m];
            let near = r.movers[m].around.iter();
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

    fn is_out(&self, m: usize) -> bool {
        let r = self.rules;
        let pos = self.state.pos[m];
        let (mut x0, mut y0) = (r.x(pos), r.y(pos));
        let (mut x1, mut y1) = (x0 + r.movers[m].w, y0 + r.movers[m].h);
        let (w, h) = (r.level.width, r.level.height);
        if x1 >= 1 && x0 < w && y1 >= 1 && y0 < h {
            return false;
        }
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

    fn auto_exit(&mut self) {
        let r = self.rules;
        let critters = (1u64 << r.critters) - 1;
        each!(m in critters & self.state.placed => {
            let pos = self.state.pos[m];
            if !r.partly_outside(m, pos) {
                continue;
            }
            let (x, y) = (r.x(pos), r.y(pos));
            let (w, h) = (r.movers[m].w, r.movers[m].h);
            let (right, bottom) = (r.level.width, r.level.height);
            let dir = if x < 0 && self.fits(m, pos - x - w) {
                Dir::Left
            } else if x + w > right && self.fits(m, pos - x + right) {
                Dir::Right
            } else if y < 0 && self.fits(m, pos - (y + h) * r.stride) {
                Dir::Up
            } else if y + h > bottom && self.fits(m, pos + (bottom - y) * r.stride) {
                Dir::Down
            } else {
                continue;
            };
            self.attempt(m, dir);
        });
    }
}
