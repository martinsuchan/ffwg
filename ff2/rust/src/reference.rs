//! The rules of the game, ported literally and slowly. This is the yardstick for the fast
//! version in `physics`; keep it simple, never optimize it.
//!
//! Hexadecimal numbers are function addresses in `Fillets2Wrapper.dll` (image base
//! 0x10000000); ff2/docs/003 explains the rules in words.

use crate::level::*;

/// Cells around the room that still belong to the grid; anything further out does not exist.
pub const MARGIN: i32 = 8;

/// A room that has not come to rest after so many actions never will. It takes shared cells to
/// get there, and the game then hangs.
pub const ENDLESS: u32 = 10_000;

/// What the room is doing; every action ends with an event (`Room::event`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Idle,
    Start,
    Turn,
    Move,
    Push,
    Fall,
    Carry,
    /// First half of a crab's step up; the second half goes in this direction.
    StepUp(Dir),
    StepUpEnd,
    /// The crab moved beyond an edge and has ground one cell below.
    StepDown,
    StepDownEnd,
    /// Snail: turned in an inner corner, went around an outer corner.
    InnerCorner,
    OuterCorner,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Body {
    pub x: i32,
    pub y: i32,
    pub placed: bool,
    pub look: Dir,
    pub stick: Dir,
    /// 0x119: fell in the last fall; such an object is not held by fish.
    pub falling: bool,
    /// 0x118: scratch, part of the current movement.
    moved: bool,
    /// The last thing that happened to it was a push, a fall or a ride (goal `move`).
    disturbed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Nothing happened, the critter cannot go there.
    Blocked,
    /// The room is at rest again and the player can continue.
    Rest,
    /// The goal was reached and nobody died until the room came to rest.
    Solved,
    /// Somebody died or the move limit was reached.
    Lost,
}

#[derive(Clone)]
pub struct Room<'a> {
    pub level: &'a Level,
    pub body: Vec<Body>,
    grid: Vec<Option<usize>>,
    action: Action,
    actor: Option<usize>,
    dying: bool,
    solved: bool,
    pub moves: u32,
}

impl<'a> Room<'a> {
    /// The room after its start: anything loose has already fallen.
    pub fn new(level: &'a Level) -> Room<'a> {
        let body = level
            .objects
            .iter()
            .map(|o| Body {
                x: o.x,
                y: o.y,
                placed: true,
                look: o.look.unwrap_or(Dir::Left),
                stick: o.stick.unwrap_or(Dir::Down),
                falling: false,
                moved: false,
                disturbed: false,
            })
            .collect();
        let mut room = Room {
            level,
            body,
            grid: Vec::new(),
            action: Action::Start,
            actor: None,
            dying: false,
            solved: false,
            moves: 0,
        };
        room.redraw();
        room.run();
        room
    }

    pub fn outcome(&self) -> Outcome {
        if self.dying {
            Outcome::Lost
        } else if self.solved {
            Outcome::Solved
        } else {
            Outcome::Rest
        }
    }

    pub fn stars_left(&self) -> usize {
        let all = self.level.objects.iter().zip(&self.body);
        all.filter(|(o, b)| o.is_star() && b.placed).count()
    }

    /// A counted move of critter number `critter` (game numbering), preceded by the free turn
    /// it may need. For a snail Left and Right choose the sense of crawling.
    pub fn step(&mut self, critter: usize, dir: Dir) -> Outcome {
        let c = self.level.critters[critter];
        if !self.body[c].placed || self.dying || self.solved {
            return Outcome::Blocked;
        }
        let species = self.species(c);
        if species == Species::Snail {
            if matches!(dir, Dir::Up | Dir::Down) {
                return Outcome::Blocked;
            }
            if self.body[c].look != dir {
                self.body[c].look = dir;
                self.action = Action::Turn;
                self.run();
            }
        } else if species.is_fish() && dir == self.body[c].look.opposite() {
            self.attempt(c, dir, false);
            self.run();
            // Partly outside and not able to leave, it turns back by itself again and again.
            if self.body[c].placed && dir == self.body[c].look.opposite() && !self.dying {
                return Outcome::Blocked;
            }
        }
        // Turned, it may leave by itself in a room that a crab's step in vain has set going.
        if !self.body[c].placed {
            return Outcome::Blocked;
        }
        if self.outcome() != Outcome::Rest {
            return self.outcome();
        }
        if !self.attempt(c, dir, true) {
            return if self.dying {
                Outcome::Lost
            } else {
                Outcome::Blocked
            };
        }
        self.run();
        self.outcome()
    }

    /// A free turn of a fish or snail on the spot. It matters when a snail is about to fall out
    /// of the room: it may crawl one more step by itself then, the way it looks.
    pub fn turn(&mut self, critter: usize) {
        let c = self.level.critters[critter];
        assert!(!self.species(c).is_crab());
        if self.body[c].placed && !self.dying && !self.solved {
            self.body[c].look = self.body[c].look.opposite();
            self.action = Action::Turn;
            self.run();
        }
    }

    /// Is something outside the room that goes only at the next event? That happens to an item
    /// when the snail that held it there left after the game had looked at the item.
    pub fn is_waiting(&self) -> bool {
        self.placed().into_iter().any(|i| self.is_out(i))
    }

    /// Would the grid be another one if it were drawn anew?
    pub fn is_stale(&self) -> bool {
        let mut fresh = self.clone();
        fresh.redraw();
        fresh.grid != self.grid
    }

    /// Does everything stand in the same places, also in the grid? Looks and marks do not count.
    pub fn same_places(&self, other: &Room) -> bool {
        self.grid == other.grid
            && self.body.iter().zip(&other.body).all(|(a, b)| {
                a.placed == b.placed && (!a.placed || (a.x, a.y, a.stick) == (b.x, b.y, b.stick))
            })
    }

    /// Drop the `falling` marks left over from the last move, as any turn of a fish does.
    pub fn forget_falls(&mut self) {
        self.body.iter_mut().for_each(|b| b.falling = false);
    }

    fn run(&mut self) {
        for _ in 0..ENDLESS {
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
        // The player never gets to move again.
        self.dying |= !self.solved;
    }

    // ---- helpers ------------------------------------------------------------------------

    fn species(&self, i: usize) -> Species {
        self.level.objects[i].critter.unwrap()
    }

    /// A placed critter (a dead one ends the room at once here).
    fn critter(&self, i: usize) -> Option<Species> {
        self.level.objects[i]
            .critter
            .filter(|_| self.body[i].placed)
    }

    fn weight(&self, i: usize) -> Weight {
        self.level.objects[i].weight
    }

    fn placed(&self) -> Vec<usize> {
        (0..self.body.len())
            .filter(|&i| self.body[i].placed)
            .collect()
    }

    /// Placed and in the grid.
    fn solid(&self) -> Vec<usize> {
        let p = self.placed();
        p.into_iter()
            .filter(|&i| self.weight(i) != Weight::None)
            .collect()
    }

    fn live_critters(&self) -> Vec<usize> {
        let all = self.level.critters.iter().copied();
        all.filter(|&i| self.body[i].placed).collect()
    }

    fn in_grid(&self, x: i32, y: i32) -> bool {
        (-MARGIN..self.level.width + MARGIN).contains(&x)
            && (-MARGIN..self.level.height + MARGIN).contains(&y)
    }

    fn cell(&self, x: i32, y: i32) -> usize {
        ((y + MARGIN) * (self.level.width + 2 * MARGIN) + x + MARGIN) as usize
    }

    /// 10013030
    pub fn at(&self, x: i32, y: i32) -> Option<usize> {
        if self.in_grid(x, y) {
            self.grid[self.cell(x, y)]
        } else {
            None
        }
    }

    /// Cells an object fills. Walls continue to the sides from the room's border columns, and
    /// up and down from its border rows (10013cd0).
    pub(crate) fn cells(&self, i: usize) -> Vec<(i32, i32)> {
        let (o, b) = (&self.level.objects[i], &self.body[i]);
        let mut out: Vec<_> = o.cells.iter().map(|&(x, y)| (b.x + x, b.y + y)).collect();
        if o.kind == Kind::Wall {
            let (w, h) = (self.level.width, self.level.height);
            for &(x, y) in &o.cells {
                for k in 1..=MARGIN {
                    if x == 0 {
                        out.push((-k, y));
                    }
                    if x == w - 1 {
                        out.push((w - 1 + k, y));
                    }
                    if y == 0 {
                        out.push((x, -k));
                    }
                    if y == h - 1 {
                        out.push((x, h - 1 + k));
                    }
                }
            }
        }
        out
    }

    /// Draw the whole grid anew; what comes later in the room's list wins a shared cell
    /// (10015330).
    pub fn redraw(&mut self) {
        let size = (self.level.width + 2 * MARGIN) * (self.level.height + 2 * MARGIN);
        self.grid = vec![None; size as usize];
        for i in self.solid() {
            self.fill(i, Some(i));
        }
    }

    /// Set the cells of `i`, whoever is in them (10013cd0, 10013f70). The game clears and draws
    /// only what moves. So where objects shared cells, one that stays behind is missing there:
    /// nothing meets it in those cells until the next `redraw`.
    fn fill(&mut self, i: usize, value: Option<usize>) {
        for (x, y) in self.cells(i) {
            if self.in_grid(x, y) {
                let c = self.cell(x, y);
                self.grid[c] = value;
            }
        }
    }

    /// The object a snail sticks to; never another critter (10013830).
    fn stuck_to(&self, i: usize) -> Option<usize> {
        if self.critter(i) != Some(Species::Snail) {
            return None;
        }
        let b = &self.body[i];
        self.at(b.x + b.stick.dx(), b.y + b.stick.dy())
            .filter(|&o| self.level.objects[o].kind != Kind::Critter)
    }

    /// Snails on an object, and the object a snail is on.
    fn glued(&self, i: usize) -> Vec<usize> {
        let mut out = self.placed();
        out.retain(|&p| self.stuck_to(p) == Some(i) || self.stuck_to(i) == Some(p));
        out
    }

    /// Other objects in the cells of `i` shifted by `d`. A wall counts without what continues it
    /// up and down from the room: nothing rests on that part.
    fn ahead(&self, i: usize, d: Dir) -> Vec<usize> {
        let height = self.level.height;
        let wall = self.level.objects[i].kind == Kind::Wall;
        let mut out: Vec<usize> = Vec::new();
        for (x, y) in self.cells(i) {
            if wall && !(0..height).contains(&y) {
                continue;
            }
            if let Some(o) = self.at(x + d.dx(), y + d.dy())
                && o != i
                && !out.contains(&o)
            {
                out.push(o);
            }
        }
        out
    }

    /// 100130e0: only crabs and snails leave the water; a turtle reaches two rows higher.
    fn can_enter(&self, i: usize, y: i32) -> bool {
        match (self.level.water_level, self.species(i)) {
            (None, _) => true,
            (_, s) if !s.is_fish() => true,
            (Some(water), Species::SeaTurtle) => water < y + 2,
            (Some(water), _) => water < y,
        }
    }

    /// 10013560
    fn fits(&self, i: usize, x: i32, y: i32) -> bool {
        self.can_enter(i, y)
            && self.level.objects[i]
                .cells
                .iter()
                .all(|&(cx, cy)| self.at(x + cx, y + cy).is_none_or(|o| o == i))
    }

    // ---- pushing ------------------------------------------------------------------------

    /// Marks in `moved` everything that goes along when critter `c` moves; None if it cannot.
    /// Some(true) if something is pushed (10016b70).
    fn push(&mut self, c: usize, d: Dir, stepping: bool) -> Option<bool> {
        self.body.iter_mut().for_each(|b| b.moved = false);
        let mut pushed = false;
        if !self.push_from(c, d, self.species(c).push(), &mut pushed) {
            return None;
        }
        if self.species(c).is_crab() {
            // A crab needs firm ground under it that does not move away.
            let (w, h) = (self.level.objects[c].w, self.level.objects[c].h);
            let (x, y) = (self.body[c].x, self.body[c].y + h + stepping as i32);
            let ground = |o: usize| !self.body[o].moved;
            if !(0..w).any(|k| self.at(x + k, y).is_some_and(ground)) {
                return None;
            }
        }
        Some(pushed)
    }

    /// 10015370
    fn push_from(&mut self, i: usize, d: Dir, force: i32, pushed: &mut bool) -> bool {
        self.body[i].moved = true;
        let ahead = self.ahead(i, d);
        for (k, o) in ahead.iter().copied().chain(self.glued(i)).enumerate() {
            if self.body[o].moved {
                // A glued object that moves already does not count as pushed, one ahead does.
                *pushed |= k < ahead.len();
                continue;
            }
            *pushed = true;
            let need = match self.weight(o) {
                Weight::Floating | Weight::Normal => 1,
                Weight::Neutral => 0,
                Weight::Heavy => 2,
                Weight::None | Weight::Static | Weight::Swim => return false,
            };
            if force < need || !self.push_from(o, d, force, pushed) {
                return false;
            }
        }
        true
    }

    /// Shift everything marked `moved` (1001ad00).
    fn execute(&mut self, d: Dir, action: Action, actor: Option<usize>) {
        let mut moved = self.solid();
        moved.retain(|&i| self.body[i].moved);
        for &i in &moved {
            self.fill(i, None);
        }
        for i in self.placed() {
            if !self.body[i].moved {
                continue;
            }
            let b = &mut self.body[i];
            b.x += d.dx();
            b.y += d.dy();
            b.disturbed = match action {
                Action::Fall | Action::Carry => true,
                _ => Some(i) != actor,
            };
        }
        for &i in &moved {
            self.fill(i, Some(i));
        }
        self.action = action;
        self.actor = actor;
    }

    // ---- the critter's move -------------------------------------------------------------

    /// 1001c2a0. False if nothing happened.
    fn attempt(&mut self, c: usize, d: Dir, count: bool) -> bool {
        let species = self.species(c);
        let done = if species.is_fish() {
            if d == self.body[c].look.opposite() {
                self.body[c].look = d;
                self.body[c].disturbed = false;
                self.action = Action::Turn;
                self.actor = Some(c);
                return true;
            }
            self.swim(c, d)
        } else if species.is_crab() {
            matches!(d, Dir::Left | Dir::Right) && self.crab(c, d)
        } else {
            self.crawl(c)
        };
        self.moves += (done && count) as u32;
        done
    }

    fn swim(&mut self, c: usize, d: Dir) -> bool {
        if !self.can_enter(c, self.body[c].y + d.dy()) {
            return false;
        }
        let Some(pushed) = self.push(c, d, false) else {
            return false;
        };
        self.execute(d, if pushed { Action::Push } else { Action::Move }, Some(c));
        if matches!(d, Dir::Up | Dir::Down) {
            // What lies on the fish follows it at once, without falling.
            for b in &mut self.body {
                b.moved = false;
                b.falling = false;
            }
            if self.gravity(d) {
                self.execute(d, Action::Carry, Some(c));
            }
        }
        true
    }

    fn crab(&mut self, c: usize, d: Dir) -> bool {
        let (w, h) = (self.level.objects[c].w, self.level.objects[c].h);
        if let Some(pushed) = self.push(c, d, false) {
            self.execute(d, if pushed { Action::Push } else { Action::Move }, Some(c));
            let (x, y) = (self.body[c].x, self.body[c].y + h);
            if (0..w).all(|k| self.at(x + k, y).is_none())
                && (0..w).any(|k| self.at(x + k, y + 1).is_some())
            {
                self.action = Action::StepDown;
            }
            return true;
        }
        // Step up: the obstacle must stand still while the crab rises.
        let Some(pushed) = self.push(c, Dir::Up, false) else {
            return false;
        };
        let x = if d == Dir::Left {
            self.body[c].x - 1
        } else {
            self.body[c].x + w
        };
        match self.at(x, self.body[c].y + h - 1) {
            Some(o) if !self.body[o].moved => {}
            _ => return false,
        }
        let before: Vec<(i32, i32)> = self.body.iter().map(|b| (b.x, b.y)).collect();
        self.execute(Dir::Up, Action::StepUp(d), Some(c));
        if pushed && self.gravity(Dir::Up) {
            self.execute(Dir::Up, Action::StepUp(d), Some(c));
        }
        if self.push(c, d, true).is_some() {
            self.action = Action::StepUp(d);
            self.actor = Some(c);
            return true;
        }
        for (b, (x, y)) in self.body.iter_mut().zip(before) {
            (b.x, b.y) = (x, y);
            b.disturbed = false;
        }
        self.redraw();
        self.action = Action::Idle;
        false
    }

    fn crawl(&mut self, c: usize) -> bool {
        if self.stuck_to(c).is_none() {
            return false;
        }
        let Body {
            x, y, look, stick, ..
        } = self.body[c];
        let f = snail_forward(look, stick);
        let a = (x + f.dx(), y + f.dy());
        let b = (a.0 + stick.dx(), a.1 + stick.dy());
        let is_critter = |o: usize| self.level.objects[o].kind == Kind::Critter;
        match (self.at(a.0, a.1), self.at(b.0, b.1)) {
            (Some(o), _) | (None, Some(o)) if is_critter(o) => return false,
            (Some(_), _) => {
                self.body[c].stick = f;
                self.body[c].disturbed = false;
                self.action = Action::InnerCorner;
                self.actor = Some(c);
                return true;
            }
            (None, None) => {
                (self.body[c].x, self.body[c].y) = b;
                self.body[c].stick = f.opposite();
                self.action = Action::OuterCorner;
            }
            (None, Some(_)) => {
                (self.body[c].x, self.body[c].y) = a;
                self.action = Action::Move;
            }
        }
        self.body[c].disturbed = false;
        self.actor = Some(c);
        self.redraw();
        true
    }

    // ---- gravity ------------------------------------------------------------------------

    /// Direction and size of the object's own pull (100136f0). No direction: it holds its
    /// place with that strength.
    fn pull(&self, i: usize) -> (Option<Dir>, i32) {
        let water = match self.level.water_level {
            Some(level) if self.body[i].y == level => 0,
            Some(level) if self.body[i].y < level => -1,
            _ => 1,
        };
        match self.weight(i) {
            Weight::None | Weight::Static => (None, 5),
            Weight::Swim => (None, self.species(i).strength()),
            Weight::Floating if water == 0 => (None, 2),
            Weight::Floating if water < 0 => (Some(Dir::Down), 3),
            Weight::Floating => (Some(Dir::Up), 2),
            Weight::Neutral if water < 0 => (Some(Dir::Down), 1),
            Weight::Neutral => (None, 0),
            Weight::Normal if water < 0 => (Some(Dir::Down), 3),
            Weight::Normal => (Some(Dir::Down), 2),
            Weight::Heavy => (Some(Dir::Down), 4),
        }
    }

    /// Marks in `rests[..][src]` everything that rests on `src` (10015860).
    fn spread(&self, i: usize, d: Dir, src: usize, rests: &mut Vec<Vec<bool>>) {
        if self.weight(i) == Weight::None
            || (self.level.objects[i].kind == Kind::Wall && i != src)
            || rests[i][src]
        {
            return;
        }
        if i != src && self.critter(i).is_some_and(Species::is_fish) {
            return;
        }
        rests[i][src] = true;
        if i != src && self.critter(i).is_some() {
            return;
        }
        for o in self.ahead(i, d.opposite()).into_iter().chain(self.glued(i)) {
            self.spread(o, d, src, rests);
        }
    }

    /// Marks in `moved` what falls in direction `d` and tells whether anything does. If that
    /// kills somebody, sets `dying` and returns false (1001bde0).
    fn gravity(&mut self, d: Dir) -> bool {
        let n = self.body.len();
        let placed = self.placed();
        self.body.iter_mut().for_each(|b| b.moved = false);
        let pull: Vec<_> = (0..n).map(|i| self.pull(i)).collect();
        let holds = |i: usize| pull[i].0.is_none_or(|p| p == d.opposite());

        // Who rests on whom: `rests` stops at critters, `above` continues through crabs
        // (10017190).
        let mut rests = vec![vec![false; n]; n];
        for &p in &placed {
            if self.weight(p) != Weight::None
                && (self.level.objects[p].kind == Kind::Wall
                    || self.critter(p).is_some()
                    || (holds(p) && pull[p].1 > 0))
            {
                self.spread(p, d, p, &mut rests);
            }
        }
        let mut above = rests.clone();
        loop {
            let mut changed = false;
            for &c in &self.live_critters() {
                if !self.species(c).is_crab() {
                    continue;
                }
                for &q in &placed {
                    if !above[c][q] {
                        continue;
                    }
                    for &r in &placed {
                        if above[r][c] && !above[r][q] {
                            above[r][q] = true;
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }

        // Strength of the support, with and without the help of fish (10015c00).
        let mut any = vec![-1; n];
        let mut firm = vec![-1; n];
        loop {
            let mut changed = false;
            for &i in &placed {
                let w = self.weight(i);
                if w == Weight::None {
                    continue;
                }
                let loose = !matches!(w, Weight::Static | Weight::Swim);
                let mut a = if holds(i) { pull[i].1 } else { -1 };
                let fall = if loose && pull[i].0 == Some(d) {
                    pull[i].1
                } else {
                    -1
                };
                let mut b = match self.critter(i) {
                    Some(s) if !s.is_hard() => -1,
                    _ => a,
                };
                if loose {
                    for &p in &placed {
                        if p != i && rests[i][p] {
                            let cap = self.critter(p).map_or(i32::MAX, Species::strength);
                            a = a.max(any[p].min(cap));
                            b = b.max(firm[p].min(cap));
                        }
                    }
                }
                if any[i] < a {
                    any[i] = a;
                    changed = true;
                }
                if firm[i] < b {
                    firm[i] = b;
                    changed = true;
                }
                let held = if self.body[i].falling {
                    firm[i]
                } else {
                    any[i]
                };
                self.body[i].moved = held < fall;
            }
            if !changed {
                break;
            }
        }
        if !self.body.iter().any(|b| b.moved) {
            return false;
        }
        for &i in &placed {
            if self.body[i].moved {
                self.drag(i, d, &any);
            }
        }
        let critters = self.live_critters();
        if critters.iter().any(|&c| self.crushed(c, &above)) {
            self.dying = true;
            return false;
        }
        for b in &mut self.body {
            b.falling |= b.moved;
        }
        true
    }

    /// A falling object takes along what is in its way and not held firmly (10016060).
    fn drag(&mut self, i: usize, d: Dir, any: &[i32]) {
        for o in self.ahead(i, d).into_iter().chain(self.glued(i)) {
            if !self.body[o].moved
                && any[o] < 5
                && !matches!(self.weight(o), Weight::None | Weight::Swim)
            {
                self.body[o].moved = true;
                self.drag(o, d, any);
            }
        }
    }

    /// 10015e50
    fn crushed(&self, c: usize, above: &[Vec<bool>]) -> bool {
        let species = self.species(c);
        let placed = self.placed();
        let falls_on = |r: usize, q: usize| self.body[r].moved && above[r][q];
        if self.body[c].moved {
            // Only a small crab can die by falling: onto a big critter.
            return !species.is_big()
                && species.is_hard()
                && self.live_critters().iter().any(|&q| {
                    !self.body[q].moved
                        && above[c][q]
                        && self.species(q).is_big()
                        && (self.species(q).is_hard()
                            || !placed
                                .iter()
                                .any(|&r| falls_on(r, q) && self.body[r].falling))
                });
        }
        if !species.is_big() {
            placed.iter().any(|&r| falls_on(r, c))
        } else {
            !species.is_hard()
                && placed
                    .iter()
                    .any(|&r| falls_on(r, c) && self.body[r].falling)
        }
    }

    // ---- end of an action ---------------------------------------------------------------

    /// What the game does when the current action ends (1001dc90). False ends the room.
    fn event(&mut self) -> bool {
        let objects = &self.level.objects;
        if self.level.goal == Goal::Move
            && objects
                .iter()
                .zip(&self.body)
                .any(|(o, b)| o.goal && b.placed && b.disturbed)
        {
            self.solved = true;
        }
        self.collect_stars();
        if self.beam_kills() || self.danger_kills() {
            self.dying = true;
            return false;
        }
        for i in self.placed() {
            if self.is_out(i) {
                self.body[i].placed = false;
                self.fill(i, None);
            }
        }
        self.solved |= self.goal_reached();
        if !self.solved && self.level.max_moves.is_some_and(|m| self.moves >= m) {
            self.dying = true;
            return false;
        }

        let actor = self.actor.filter(|&c| self.body[c].placed);
        if let (Action::StepUp(d), Some(c)) = (self.action, actor) {
            match self.push(c, d, true) {
                Some(_) => self.execute(d, Action::StepUpEnd, Some(c)),
                // Stuck in the middle of the step: the game tries again for ever.
                None => {
                    self.dying |= !self.solved;
                    return false;
                }
            }
        } else {
            if self.action != Action::Fall {
                self.body.iter_mut().for_each(|b| b.falling = false);
            }
            if let (Action::StepDown, Some(c)) = (self.action, self.actor)
                && self.fits(c, self.body[c].x, self.body[c].y + 1)
                && self.gravity(Dir::Down)
            {
                self.execute(Dir::Down, Action::Fall, Some(c));
                self.body[c].disturbed = false;
                self.action = Action::StepDownEnd;
                self.body.iter_mut().for_each(|b| b.falling = false);
                return true;
            }
            let down = !self.dying && self.gravity(Dir::Down);
            if down {
                self.execute(Dir::Down, Action::Fall, self.actor);
            }
            let up = !self.dying && self.gravity(Dir::Up);
            if up {
                self.execute(Dir::Up, Action::Fall, self.actor);
            }
            if self.dying {
                return false;
            }
            if !down && !up {
                self.action = Action::Idle;
            }
        }
        self.auto_exit();
        !self.dying
    }

    /// 1001b5f0
    fn collect_stars(&mut self) {
        let corner = match (self.action, self.actor) {
            (Action::OuterCorner, Some(c)) => {
                let b = &self.body[c];
                let f = snail_forward(b.look, b.stick);
                Some((b.x - f.dx(), b.y - f.dy()))
            }
            _ => None,
        };
        for i in self.placed() {
            if !self.level.objects[i].is_star() {
                continue;
            }
            let touched = self
                .cells(i)
                .iter()
                .any(|&(x, y)| self.at(x, y).is_some_and(|o| self.critter(o).is_some()));
            if touched || corner == Some((self.body[i].x, self.body[i].y)) {
                self.body[i].placed = false;
            }
        }
    }

    /// 1001cc50
    fn beam_kills(&self) -> bool {
        let (w, h) = (self.level.width, self.level.height);
        let inside = |x, y| (0..w).contains(&x) && (0..h).contains(&y);
        for i in self.placed() {
            for beam in &self.level.objects[i].beams {
                let (mut x, mut y) = (self.body[i].x + beam.x, self.body[i].y + beam.y);
                loop {
                    (x, y) = (x + beam.dir.dx(), y + beam.dir.dy());
                    if !inside(x, y) {
                        break;
                    }
                    if let Some(o) = self.at(x, y) {
                        if self.critter(o).is_some_and(|s| s != Species::SeaTurtle) {
                            return true;
                        }
                        break;
                    }
                }
            }
        }
        false
    }

    /// 1001ce90. Only the shape itself is dangerous, not what a wall adds around the room.
    fn danger_kills(&self) -> bool {
        self.placed()
            .into_iter()
            .filter(|&i| self.level.objects[i].dangerous)
            .any(|i| {
                let b = &self.body[i];
                let shape = self.level.objects[i].cells.iter();
                shape.map(|&(x, y)| (b.x + x, b.y + y)).any(|(x, y)| {
                    [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)]
                        .iter()
                        .any(|(dx, dy)| {
                            self.at(x + dx, y + dy)
                                .filter(|&o| o != i)
                                .and_then(|o| self.critter(o))
                                .is_some_and(|s| s != Species::SeaTurtle)
                        })
                })
            })
    }

    /// Completely outside the room, snails stuck to it included (100156d0).
    fn is_out(&self, i: usize) -> bool {
        let (o, b) = (&self.level.objects[i], &self.body[i]);
        let (mut x0, mut y0, mut x1, mut y1) = (b.x, b.y, b.x + o.w, b.y + o.h);
        for s in self.live_critters() {
            if self.stuck_to(s) == Some(i) {
                x0 = x0.min(self.body[s].x);
                y0 = y0.min(self.body[s].y);
                x1 = x1.max(self.body[s].x + 1);
                y1 = y1.max(self.body[s].y + 1);
            }
        }
        x1 < 1 || x0 >= self.level.width || y1 < 1 || y0 >= self.level.height
    }

    fn goal_reached(&self) -> bool {
        let objects = &self.level.objects;
        let mut goals = (0..objects.len()).filter(|&i| objects[i].goal);
        match self.level.goal {
            Goal::Standard => self.live_critters().is_empty(),
            Goal::GetOut => goals.all(|i| !self.body[i].placed),
            Goal::Move => false,
            Goal::GetOnPlace => goals.all(|i| {
                self.cells(i)
                    .iter()
                    .all(|c| self.level.goal_cells.contains(c))
            }),
        }
    }

    /// A critter that is partly outside leaves by itself (10014220).
    fn auto_exit(&mut self) {
        for c in self.live_critters() {
            let (w, h) = (self.level.objects[c].w, self.level.objects[c].h);
            let (x, y) = (self.body[c].x, self.body[c].y);
            let dir = if x < 0 && self.fits(c, -w, y) {
                Dir::Left
            } else if x + w > self.level.width && self.fits(c, self.level.width, y) {
                Dir::Right
            } else if y < 0 && self.fits(c, x, -h) {
                Dir::Up
            } else if y + h > self.level.height && self.fits(c, x, self.level.height) {
                Dir::Down
            } else {
                continue;
            };
            self.attempt(c, dir, false);
        }
    }
}
