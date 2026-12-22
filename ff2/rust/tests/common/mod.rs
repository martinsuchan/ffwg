//! Helpers of the test files: comparing the fast physics with the literal rules, and random
//! small rooms.
#![allow(dead_code)]

use ff2solve::level::{Beam, Dir, Goal, Kind, Level, Object, Species, Weight};
use ff2solve::{physics, reference};

pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
}

/// The first difference between the two rooms.
pub fn compare(slow: &reference::Room, fast: &physics::Room) -> Option<String> {
    let r = fast.rules;
    for (m, mover) in r.movers.iter().enumerate() {
        let b = &slow.body[mover.object];
        let placed = fast.state.placed >> m & 1 != 0;
        if b.placed != placed {
            return Some(format!(
                "object {}: placed {} / {placed}",
                mover.object, b.placed
            ));
        }
        if !placed {
            continue;
        }
        let pos = fast.state.pos[m];
        if (b.x, b.y) != (r.x(pos), r.y(pos)) {
            let fast = (r.x(pos), r.y(pos));
            return Some(format!(
                "object {}: {:?} / {fast:?}",
                mover.object,
                (b.x, b.y)
            ));
        }
        if b.stick != fast.state.stick[m] {
            return Some(format!("object {}: stick", mover.object));
        }
    }
    if slow.stars_left() != fast.state.stars.count_ones() as usize {
        return Some("stars".into());
    }
    // Who is in each cell, also where movers overlap.
    let level = &r.level;
    for y in 0..level.height {
        for x in 0..level.width {
            let v = fast.grid()[r.cell(x, y) as usize] as usize;
            let quick = match v {
                0 => None,
                v if v <= r.movers.len() => Some(r.movers[v - 1].object),
                _ => Some(usize::MAX),
            };
            let literal = slow.at(x, y).map(|o| match level.objects[o].weight {
                ff2solve::level::Weight::Static => usize::MAX,
                _ => o,
            });
            if quick != literal {
                return Some(format!("cell {x},{y}: object {literal:?} / {quick:?}"));
            }
        }
    }
    None
}

/// The grid of `fast` is the one a fresh room draws for its state.
pub fn same_grid(rules: &physics::Rules, fast: &physics::Room, what: &str) -> Result<(), String> {
    let mut fresh = physics::Room::new(rules);
    fresh.load(&fast.state);
    match fast.grid() == fresh.grid() {
        true => Ok(()),
        false => Err(format!("{}: grid differs after {what}", rules.level.name)),
    }
}

pub fn state_of(r: &physics::Rules, slow: &reference::Room) -> physics::State {
    let mut s = r.start.clone();
    s.placed = 0;
    for (m, mover) in r.movers.iter().enumerate() {
        let b = &slow.body[mover.object];
        if b.placed {
            s.placed |= 1 << m;
            s.pos[m] = r.cell(b.x, b.y);
        }
        s.stick[m] = b.stick;
    }
    // Stars taken while the room came to rest at its start are not in the rules at all.
    let left = |star: &physics::Star| {
        let mut all = r.level.objects.iter().zip(&slow.body);
        all.any(|(o, b)| o.is_star() && b.placed && r.cell(b.x, b.y) == star.cell)
    };
    let stars = r.stars.iter().enumerate().filter(|(_, star)| left(star));
    s.stars = stars.fold(0, |set, (i, _)| set | 1 << i);
    s.odd = r.odd_cells(&s, slow);
    if r.strict {
        let snail = |m: &usize| r.movers[*m].species == Some(Species::Snail);
        let snails = (0..r.critters).filter(snail).fold(0, |set, m| set | 1 << m);
        s.looks = looks_right(&r.level, slow) & snails & s.placed;
    }
    s
}

/// The critters that look to the right.
pub fn looks_right(level: &Level, room: &reference::Room) -> u64 {
    let looks = level.critters.iter().map(|&i| room.body[i].look);
    let right = looks.enumerate().filter(|(_, look)| *look == Dir::Right);
    right.fold(0, |set, (c, _)| set | 1 << c)
}

fn object(kind: Kind, weight: Weight, x: i32, y: i32, shape: String) -> Object {
    Object {
        name: String::new(),
        kind,
        weight,
        critter: None,
        x,
        y,
        look: None,
        stick: None,
        dangerous: false,
        goal: false,
        beams: Vec::new(),
        shape,
        cells: Vec::new(),
        w: 0,
        h: 0,
    }
}

/// A corridor open on both sides, with the small fish two cells from the left end and a star at
/// the right one. Three moves solve the room without the star, four with it.
pub fn corridor() -> Level {
    let mut wall = object(Kind::Wall, Weight::Static, 0, 0, String::new());
    wall.shape = "XXXXXXXX
........
XXXXXXXX"
        .into();
    let mut fish = object(Kind::Critter, Weight::Swim, 2, 1, "XXX".into());
    fish.critter = Some(Species::SmallFish);
    fish.look = Some(Dir::Left);
    let star = object(Kind::Item, Weight::None, 7, 1, "X".into());
    let mut level = Level {
        name: "Corridor".into(),
        number: Some(7),
        title: Some("The Corridor".into()),
        title_cs: None,
        chapter: None,
        width: 8,
        height: 3,
        water_level: None,
        goal: Goal::Standard,
        max_moves: None,
        goal_cells: Vec::new(),
        objects: vec![wall, fish, star],
        critters: Vec::new(),
    };
    level.finish().unwrap();
    level
}

/// As `random_room`, but some items share cells with others or with critters from the start. In
/// ordinary rooms that takes a rare chain of falls.
pub fn overlapping_room(r: &mut Random) -> Level {
    let mut level = ordered_room(r);
    let wall: Vec<(i32, i32)> = level.objects[0].cells.clone();
    for o in &mut level.objects[1..] {
        if o.kind == Kind::Item && !o.is_star() && r.below(3) != 0 {
            let (x, y) = (o.x + r.below(3) as i32 - 1, o.y + r.below(3) as i32 - 1);
            let inside = |&(a, b): &(i32, i32)| {
                let (a, b) = (x + a, y + b);
                let room = (0..level.width).contains(&a) && (0..level.height).contains(&b);
                room && !wall.contains(&(a, b))
            };
            if o.cells.iter().all(inside) {
                (o.x, o.y) = (x, y);
            }
        }
    }
    shuffled(r, level)
}

/// The order of the objects matters where the game looks at one after another.
fn shuffled(r: &mut Random, mut level: Level) -> Level {
    for i in (1..level.objects.len()).rev() {
        level.objects.swap(i, r.below(i + 1));
    }
    level.finish().unwrap();
    level
}

pub fn random_room(r: &mut Random) -> Level {
    let level = ordered_room(r);
    shuffled(r, level)
}

/// A small room with walls, holes to the outside, one to three critters and a few items, all
/// drawn by lot. It may well be impossible to solve; it always obeys the rules for a room.
fn ordered_room(r: &mut Random) -> Level {
    let (w, h) = (6 + r.below(6) as i32, 4 + r.below(5) as i32);
    let size = (w * h) as usize;
    let at = |x: i32, y: i32| (y * w + x) as usize;
    let mut free = vec![true; size];
    let mut wall = vec![false; size];
    let scattered = r.below(4) * 4;
    for y in 0..h {
        for x in 0..w {
            let border = x == 0 || y == 0 || x == w - 1 || y == h - 1;
            wall[at(x, y)] = border || r.below(100) < scattered;
        }
    }
    for _ in 0..1 + r.below(3) {
        let (long, side) = (2 + r.below(3) as i32, r.below(4));
        let from = r.below(if side < 2 { h } else { w } as usize) as i32;
        for k in from..from + long {
            match side {
                0 if k < h => wall[at(0, k)] = false,
                1 if k < h => wall[at(w - 1, k)] = false,
                2 if k < w => wall[at(k, 0)] = false,
                3 if k < w => wall[at(k, h - 1)] = false,
                _ => {}
            }
        }
    }
    if !wall.contains(&true) {
        wall[at(0, h - 1)] = true;
    }
    let text = |w: i32, h: i32, filled: &dyn Fn(i32, i32) -> bool| {
        let row = |y| (0..w).map(move |x| if filled(x, y) { 'X' } else { '.' });
        let rows: Vec<String> = (0..h).map(|y| row(y).collect()).collect();
        rows.join("\n")
    };
    let mut walls = object(
        Kind::Wall,
        Weight::Static,
        0,
        0,
        text(w, h, &|x, y| wall[at(x, y)]),
    );
    for (f, &filled) in free.iter_mut().zip(&wall) {
        *f = !filled;
    }
    if r.below(12) == 0 {
        walls.dangerous = true;
    }
    if r.below(8) == 0 {
        let solid: Vec<usize> = (0..size).filter(|&c| wall[c]).collect();
        let c = solid[r.below(solid.len())] as i32;
        let dir = Dir::ALL[r.below(4)];
        let (x, y) = (c % w, c / w);
        walls.beams.push(Beam { x, y, dir });
    }
    let mut objects = vec![walls];

    // A free place for a shape, if a few tries find one.
    let mut place = |r: &mut Random, cells: &[(i32, i32)]| {
        for _ in 0..30 {
            let (x, y) = (r.below(w as usize) as i32, r.below(h as usize) as i32);
            let inside = |&(a, b): &(i32, i32)| x + a < w && y + b < h && free[at(x + a, y + b)];
            if cells.iter().all(inside) {
                for &(a, b) in cells {
                    free[at(x + a, y + b)] = false;
                }
                return Some((x, y));
            }
        }
        None
    };
    for _ in 0..1 + r.below(3) {
        // Sizes of the game, or smaller ones, which leave more room to move.
        let (species, (cw, ch), weight) = match r.below(7) {
            0 => (Species::SmallFish, (3, 1), Weight::Swim),
            1 => (Species::BigFish, (4, 2), Weight::Swim),
            2 => (Species::SmallCrab, (2, 1), Weight::Normal),
            3 => (Species::BigCrab, (3, 2), Weight::Heavy),
            4 => (Species::Seahorse, (1, 2), Weight::Swim),
            5 => (Species::SeaTurtle, (5, 3), Weight::Swim),
            _ => (Species::Snail, (1, 1), Weight::Neutral),
        };
        let small = species != Species::Snail && r.below(2) == 0;
        let (cw, ch) = if small {
            (1 + r.below(2) as i32, 1)
        } else {
            (cw, ch)
        };
        let cells: Vec<(i32, i32)> = (0..cw * ch).map(|k| (k % cw, k / cw)).collect();
        let Some((x, y)) = place(r, &cells) else {
            continue;
        };
        let mut o = object(Kind::Critter, weight, x, y, text(cw, ch, &|_, _| true));
        o.critter = Some(species);
        o.look = Some(Dir::ALL[r.below(2)]);
        o.stick = (species == Species::Snail).then(|| Dir::ALL[r.below(4)]);
        objects.push(o);
    }
    let mut last: Option<(Vec<(i32, i32)>, Object)> = None;
    for _ in 0..r.below(6) {
        // Sometimes one more of the same, since the searches treat equal items as one.
        let (cells, mut o) = match last.take() {
            Some(same) if r.below(3) == 0 => same,
            _ => {
                let mut cells = vec![(0, 0)];
                for _ in 0..r.below(5) {
                    let (x, y) = cells[r.below(cells.len())];
                    let d = Dir::ALL[r.below(4)];
                    if !cells.contains(&(x + d.dx(), y + d.dy())) {
                        cells.push((x + d.dx(), y + d.dy()));
                    }
                }
                let x0 = cells.iter().map(|c| c.0).min().unwrap();
                let y0 = cells.iter().map(|c| c.1).min().unwrap();
                for c in &mut cells {
                    *c = (c.0 - x0, c.1 - y0);
                }
                let iw = cells.iter().map(|c| c.0).max().unwrap() + 1;
                let ih = cells.iter().map(|c| c.1).max().unwrap() + 1;
                let weight = match r.below(8) {
                    0..4 => Weight::Normal,
                    4 | 5 => Weight::Heavy,
                    6 => Weight::Neutral,
                    _ => Weight::Floating,
                };
                let shape = text(iw, ih, &|x, y| cells.contains(&(x, y)));
                let mut o = object(Kind::Item, weight, 0, 0, shape);
                o.dangerous = r.below(12) == 0;
                if r.below(12) == 0 {
                    let (x, y) = cells[r.below(cells.len())];
                    let dir = Dir::ALL[r.below(4)];
                    o.beams.push(Beam { x, y, dir });
                }
                (cells, o)
            }
        };
        let Some((x, y)) = place(r, &cells) else {
            continue;
        };
        (o.x, o.y) = (x, y);
        objects.push(o.clone());
        last = Some((cells, o));
    }
    let items = objects.iter().filter(|o| o.kind == Kind::Item).count();
    for _ in 0..r.below(3) {
        if let Some((x, y)) = place(r, &[(0, 0)]) {
            objects.push(object(Kind::Item, Weight::None, x, y, "X".into()));
        }
    }
    let goal = match r.below(10) {
        0 if items > 0 => Goal::GetOut,
        1 | 2 if items > 0 => Goal::Move,
        3 if items > 0 => Goal::GetOnPlace,
        _ => Goal::Standard,
    };
    let mut goal_cells = Vec::new();
    if goal != Goal::Standard {
        let mut left = 1 + r.below(2);
        for o in objects.iter_mut().filter(|o| o.kind == Kind::Item) {
            o.goal = left > 0 && !o.is_star();
            left -= o.goal as usize;
        }
        let (x0, y0) = (r.below(w as usize) as i32, r.below(h as usize) as i32);
        for y in y0..(y0 + 3).min(h) {
            goal_cells.extend((x0..(x0 + 4).min(w)).map(|x| (x, y)));
        }
    }
    let mut level = Level {
        name: "random".into(),
        number: None,
        title: None,
        title_cs: None,
        chapter: None,
        width: w,
        height: h,
        water_level: (r.below(4) == 0).then(|| 1 + r.below(h as usize - 1) as i32),
        goal,
        max_moves: None,
        goal_cells,
        objects,
        critters: Vec::new(),
    };
    level.finish().unwrap();
    level
}

/// The room as text, for messages: walls `#`, stars `*`, critters by their letter in capitals
/// for the look to the right, items by their number.
pub fn describe(level: &Level) -> String {
    let mut out = vec![vec!['.'; level.width as usize]; level.height as usize];
    let mut notes = String::new();
    for (i, o) in level.objects.iter().enumerate() {
        let c = match (o.kind, o.critter) {
            (Kind::Wall, _) => '#',
            (_, Some(s)) => s.letter(),
            _ if o.is_star() => '*',
            _ => char::from_digit(i as u32, 36).unwrap(),
        };
        for &(x, y) in &o.cells {
            out[(o.y + y) as usize][(o.x + x) as usize] = c;
        }
        if !o.is_star() {
            let looks = (o.look, o.stick, o.dangerous, o.goal);
            notes += &format!("  {i} {c} {:?} {looks:?} beams {:?}\n", o.weight, o.beams);
        }
    }
    let rows: Vec<String> = out.iter().map(|r| r.iter().collect()).collect();
    format!(
        "\n{}\n  water {:?}, goal {:?} {:?}\n{notes}",
        rows.join("\n"),
        level.water_level,
        level.goal,
        level.goal_cells
    )
}

/// Who is in each cell of the room and the two around it, objects by their number.
pub fn draw(level: &Level, room: &reference::Room) -> String {
    let mut out = String::new();
    for y in -2..level.height + 2 {
        for x in -2..level.width + 2 {
            let c = room.at(x, y).map(|o| match level.objects[o].kind {
                Kind::Wall => '#',
                _ => char::from_digit(o as u32, 36).unwrap(),
            });
            out.push(c.unwrap_or('.'));
        }
        out.push('\n');
    }
    let snails = room
        .body
        .iter()
        .enumerate()
        .filter(|(i, b)| b.placed && level.objects[*i].critter == Some(Species::Snail));
    for (i, b) in snails {
        out += &format!("  snail {i} on its {:?}\n", b.stick);
    }
    out
}
