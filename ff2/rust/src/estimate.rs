//! Lower bounds on the moves still needed, from distances that ignore everything but walls.
//!
//! Some critters get nowhere except by their own counted moves: fish, and crabs that nobody
//! in the room is strong enough to push. The distances of all these to their goals add up.
//! Others, and items, are also pushed and dropped. Still, one counted move shifts each of them
//! by at most one cell to a side and one up, while falling is free. So their distances count
//! singly, but together with the distances of those critters that cannot push them.
//!
//! A star needs some critter to come by: the best detour over all critters. Every part changes
//! by at most one with each move, which makes the bound consistent: A* never has to reopen.
//!
//! Items that can never move again (`stuck`) are walls for all distances. Which ones are stuck
//! depends only on the layout, so each layout carries a tag naming its map of distances. The
//! set of stuck items only grows, which keeps the bound consistent. But where movers can share
//! cells (`Rules::may_share`), others can go through a stuck item that got lost from the game's
//! grid. So there nothing counts as stuck in the estimate for the whole room.
//!
//! Where a marked object has to be moved, nobody has a place to go. There `contact` counts
//! the moves until something can happen to it.

use crate::codec::Codec;
use crate::contact::Contact;
use crate::level::*;
use crate::physics::{Rules, State};
use crate::stuck::{StuckItems, bits};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

pub const NEVER: u32 = u16::MAX as u32;

/// Tag of a layout from which the aim is out of reach.
const DEAD: u32 = u32::MAX;
/// Maps beyond this number, or beyond the bytes, are not made; tag 0 does without stuck items.
const MOST_MAPS: usize = 1 << 16;
const MOST_MAP_BYTES: usize = 1 << 30;

type Distances = Arc<[u16]>;

struct Field {
    /// Cell -> moves to the mover's goal.
    goal: Distances,
    /// Star -> cell -> moves until the mover touches the star.
    star: Vec<Distances>,
    /// Star -> moves from the best place on the star to the goal.
    star_goal: Vec<u16>,
}

type Map = Vec<Option<Field>>;

/// What is done about stuck items.
enum OnStuck {
    /// They become walls in a map of their own.
    Walls {
        maps: Box<[OnceLock<Map>]>,
        /// Cells of the stuck items and the goal items among them -> number of the map.
        numbers: Mutex<FxHashMap<Vec<i32>, u32>>,
        most: usize,
    },
    /// Each has to be where an equal item is in the target.
    InPlace(State),
}

pub struct Estimate<'a> {
    rules: &'a Rules,
    codec: &'a Codec<'a>,
    items_stuck: StuckItems,
    on_stuck: OnStuck,
    /// Where each mover has to go.
    targets: Vec<Option<Vec<i32>>>,
    /// Critters that only move by themselves.
    alone: u64,
    critters: u64,
    /// Items that have somewhere to go.
    items: u64,
    /// Distances when nothing is stuck.
    base: Map,
    /// Stars that have to be collected, and stars that must stay.
    collect: u64,
    keep: u64,
    /// Sets of equal movers, and how many of each set must not have left.
    stay: Vec<(u64, u32)>,
    /// Force needed to push each mover.
    need: Vec<usize>,
    /// `weaker[k]`: the `alone` critters too weak to push a mover that needs force `k`.
    weaker: [u64; 3],
    /// Movers that must not have left: they have to end up in the goal area.
    needed: u64,
    /// For the object that has to be moved.
    contact: Option<Contact<'a>>,
}

/// Distance fields that many estimates of one room share.
#[derive(Default)]
pub struct Fields {
    known: HashMap<(usize, Vec<i32>), Distances>,
}

impl Fields {
    fn get(&mut self, rules: &Rules, codec: &Codec, m: usize, targets: Vec<i32>) -> Distances {
        if self.known.len() > 20_000 {
            self.known.clear();
        }
        let key = (codec.table_of(m), targets);
        if let Some(d) = self.known.get(&key) {
            return d.clone();
        }
        let d: Distances = distances(rules, codec, m, &key.1, &[]).into();
        self.known.insert(key, d.clone());
        d
    }
}

fn has_crabs(rules: &Rules) -> bool {
    let mut movers = rules.movers.iter();
    movers.any(|m| m.species.is_some_and(Species::is_crab))
}

/// Makes the distances of critter `m` to each star, given those to its goal.
fn to_stars(
    rules: &Rules,
    codec: &Codec,
    m: usize,
    goal: &Distances,
    mut get: impl FnMut(Vec<i32>) -> Distances,
) -> (Vec<Distances>, Vec<u16>) {
    let crabs = has_crabs(rules);
    let mut star = Vec::new();
    let mut star_goal = Vec::new();
    for s in &rules.stars {
        let cells = rules.movers[m].cells.iter();
        let mut from: Vec<i32> = cells
            .map(|c| s.cell - c)
            .filter(|&p| codec.reachable(m, p))
            .collect();
        if rules.movers[m].species == Some(Species::Snail) {
            // A snail also takes a star when it passes it in an outer corner, which ends
            // next to the star.
            let near = [-1, 1, -rules.stride, rules.stride].map(|d| s.cell + d);
            from.extend(near.iter().filter(|&&p| codec.reachable(m, p)));
        }
        if crabs && !rules.is_fish(m) {
            // A crab climbing a step first rises, with its load, and takes a star there, then
            // goes to the side, all in one move. So it can end beside a place on the star.
            let beside: Vec<i32> = from.iter().flat_map(|p| [p - 1, p + 1]).collect();
            from.extend(beside.iter().filter(|&&p| codec.reachable(m, p)));
        }
        let on = from.iter().map(|&p| goal[p as usize]).min();
        star_goal.push(on.unwrap_or(u16::MAX));
        star.push(get(from));
    }
    (star, star_goal)
}

/// Cheapest way from every cell to one of the targets, by unit steps over places of mover `m`.
/// `blocked`: cells that count as walls too, or empty.
fn distances(
    rules: &Rules,
    codec: &Codec,
    m: usize,
    targets: &[i32],
    blocked: &[bool],
) -> Vec<u16> {
    let fits = |p: i32| {
        blocked.is_empty() || !(rules.movers[m].cells.iter()).any(|&c| blocked[(p + c) as usize])
    };
    let crabs = has_crabs(rules);
    let snail = rules.movers[m].species == Some(Species::Snail);
    let mut steps = vec![(-1, 0, 1), (1, 0, 1), (0, -1, 1), (0, 1, 1)];
    if !rules.is_fish(m) {
        // Anything can fall, or be pressed down by something falling.
        steps[3].2 = 0;
        // Ice lifts what lies on it.
        steps[2].2 = !rules.has_floating() as u16;
        // A crab climbing a step moves its load up and to the side at once.
        if crabs || snail {
            steps.extend([(-1, -1, 1), (1, -1, 1)]);
        }
    }
    let mut dist = vec![u16::MAX; rules.walls.len()];
    let mut todo = VecDeque::new();
    for &t in targets.iter().filter(|&&t| fits(t)) {
        dist[t as usize] = 0;
        todo.push_back(t);
    }
    while let Some(q) = todo.pop_front() {
        let here = dist[q as usize];
        for &(dx, dy, cost) in &steps {
            let p = q - dx - dy * rules.stride;
            if p < 0 || p as usize >= dist.len() || !codec.reachable(m, p) {
                continue;
            }
            // A critter partly outside goes on by itself, and can fall on the way.
            let cost = if m < rules.critters && rules.leaves(m, p, dx, dy) {
                0
            } else {
                cost
            };
            if here + cost < dist[p as usize] && fits(p) {
                dist[p as usize] = here + cost;
                if cost == 0 {
                    todo.push_front(p);
                } else {
                    todo.push_back(p);
                }
            }
        }
    }
    dist
}

impl<'a> Estimate<'a> {
    /// Estimate for finishing the room.
    pub fn new(rules: &'a Rules, codec: &'a Codec<'a>, all_stars: bool) -> Estimate<'a> {
        let level = &rules.level;
        let mut shared = Fields::default();
        let targets = |m: usize| -> Option<Vec<i32>> {
            match level.goal {
                Goal::Standard if m < rules.critters => Some(codec.exits(m)),
                Goal::GetOut if rules.is_goal(m) => Some(codec.exits(m)),
                Goal::GetOnPlace if rules.is_goal(m) => {
                    let inside = |&p: &i32| {
                        rules.movers[m]
                            .cells
                            .iter()
                            .all(|&c| level.goal_cells.contains(&(rules.x(p + c), rules.y(p + c))))
                    };
                    Some(codec.places(m).iter().copied().filter(inside).collect())
                }
                _ => None,
            }
        };
        let collect = if all_stars { rules.start.stars } else { 0 };
        let words = rules.walls.len() * (rules.critters * (1 + rules.stars.len()));
        let on_stuck = OnStuck::Walls {
            maps: (0..MOST_MAPS).map(|_| OnceLock::new()).collect(),
            numbers: Mutex::default(),
            most: MOST_MAPS.min(MOST_MAP_BYTES / (2 * words)),
        };
        let mut e = Self::build(
            rules,
            codec,
            &mut shared,
            targets,
            collect,
            0,
            Vec::new(),
            on_stuck,
        );
        if rules.may_share() {
            e.items_stuck = StuckItems::none();
        }
        let marked: Vec<usize> = (0..rules.movers.len())
            .filter(|&m| rules.is_goal(m))
            .collect();
        if level.goal == Goal::Move && marked.len() == 1 && marked[0] >= rules.critters {
            e.contact = Some(Contact::new(rules, codec));
        }
        e
    }

    /// Estimate for getting the room into the state `to`.
    pub fn toward(
        rules: &'a Rules,
        codec: &'a Codec<'a>,
        shared: &mut Fields,
        to: &State,
    ) -> Estimate<'a> {
        let targets = |m: usize| -> Option<Vec<i32>> {
            // Equal movers can stand in for each other.
            let mut out = Vec::new();
            let mut leaves = false;
            for k in codec.equal_to(m) {
                if to.placed >> k & 1 != 0 {
                    out.push(to.pos[k]);
                } else {
                    leaves = true;
                }
            }
            if leaves {
                out.extend(codec.exits(m));
            }
            out.sort_unstable();
            out.dedup();
            Some(out)
        };
        let collect = rules.start.stars & !to.stars;
        let stay = (0..rules.movers.len())
            .filter(|&m| codec.equal_to(m).next() == Some(m))
            .map(|m| codec.equal_to(m).fold(0u64, |set, k| set | 1 << k))
            .map(|set| (set, (to.placed & set).count_ones()))
            .filter(|&(_, n)| n > 0)
            .collect();
        let on_stuck = OnStuck::InPlace(to.clone());
        Self::build(
            rules, codec, shared, targets, collect, to.stars, stay, on_stuck,
        )
    }

    /// Estimate for getting the critters where they are in `to`, and the stars taken there.
    pub fn critters_toward(
        rules: &'a Rules,
        codec: &'a Codec<'a>,
        shared: &mut Fields,
        to: &State,
    ) -> Estimate<'a> {
        let mut e = Self::toward(rules, codec, shared, to);
        e.items = 0;
        e.keep = 0;
        e.stay.retain(|&(set, _)| set & e.critters != 0);
        e
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        rules: &'a Rules,
        codec: &'a Codec<'a>,
        shared: &mut Fields,
        targets: impl Fn(usize) -> Option<Vec<i32>>,
        collect: u64,
        keep: u64,
        stay: Vec<(u64, u32)>,
        on_stuck: OnStuck,
    ) -> Estimate<'a> {
        let critters = (1u64 << rules.critters) - 1;
        let mut items = 0;
        let nowhere: Distances = vec![0; rules.walls.len()].into();
        let targets: Vec<_> = (0..rules.movers.len()).map(targets).collect();
        let base = (0..rules.movers.len())
            .map(|m| {
                if critters >> m & 1 == 0 {
                    targets[m].as_ref()?;
                    items |= 1 << m;
                }
                let goal = match &targets[m] {
                    Some(t) => shared.get(rules, codec, m, t.clone()),
                    None => nowhere.clone(),
                };
                let (star, star_goal) = if critters >> m & 1 != 0 && collect != 0 {
                    let get = |from| shared.get(rules, codec, m, from);
                    to_stars(rules, codec, m, &goal, get)
                } else {
                    (Vec::new(), Vec::new())
                };
                Some(Field {
                    goal,
                    star,
                    star_goal,
                })
            })
            .collect();
        let needed = match rules.level.goal {
            Goal::GetOnPlace => (0..rules.movers.len())
                .filter(|&m| rules.is_goal(m))
                .fold(0, |s, m| s | 1 << m),
            _ => 0,
        };
        let need: Vec<usize> = (rules.movers.iter())
            .map(|m| m.weight.force().min(2) as usize)
            .collect();
        // A snail crawls and pushes nothing.
        let force = |c: usize| match rules.movers[c].species.unwrap() {
            Species::Snail => -1,
            s => s.push(),
        };
        let set = |keep: &dyn Fn(usize) -> bool| {
            (0..rules.critters)
                .filter(|&c| keep(c))
                .fold(0u64, |s, c| s | 1 << c)
        };
        let alone = set(&|c| {
            let pushed = |by: usize| by != c && force(by) >= need[c] as i32;
            rules.is_fish(c) || !(0..rules.critters).any(pushed)
        });
        let weaker = [0, 1, 2].map(|k| alone & set(&|c| force(c) < k));
        Estimate {
            rules,
            codec,
            items_stuck: StuckItems::new(rules),
            on_stuck,
            targets,
            alone,
            need,
            weaker,
            critters,
            items,
            base,
            collect,
            keep,
            stay,
            needed,
            contact: None,
        }
    }

    /// Tag of the layout of `s`: which distances to use, given the items stuck there.
    pub fn tag(&self, s: &State) -> u32 {
        let stuck = self.items_stuck.find(self.rules, s);
        match (self.map_number(s, stuck), &self.contact) {
            (DEAD, _) => DEAD,
            (n, None) => n,
            (n, Some(contact)) => contact.number(s, stuck, n),
        }
    }

    /// Number of the map for the stuck items of `s`.
    fn map_number(&self, s: &State, stuck: u64) -> u32 {
        if stuck == 0 {
            return 0;
        }
        let (maps, numbers, most) = match &self.on_stuck {
            OnStuck::Walls {
                maps,
                numbers,
                most,
            } => (maps, numbers, *most),
            OnStuck::InPlace(to) => {
                let fine = bits(stuck).all(|m| {
                    (self.codec.equal_to(m))
                        .any(|k| to.placed >> k & 1 != 0 && to.pos[k] == s.pos[m])
                });
                return if fine { 0 } else { DEAD };
            }
        };
        let arrived = |m: usize| self.targets[m].as_ref().unwrap().contains(&s.pos[m]);
        if bits(stuck & self.items).any(|m| !arrived(m)) {
            return DEAD;
        }
        thread_local! {
            static CELLS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
        }
        CELLS.with_borrow_mut(|cells| {
            cells.clear();
            for m in bits(stuck) {
                cells.extend(self.rules.movers[m].cells.iter().map(|c| s.pos[m] + c));
            }
            cells.sort_unstable();
            let number = {
                let mut numbers = numbers.lock().unwrap();
                match numbers.get(&cells[..]) {
                    Some(&n) => n,
                    None if numbers.len() + 1 < most => {
                        let n = numbers.len() as u32 + 1;
                        numbers.insert(cells.clone(), n);
                        n
                    }
                    None => return 0,
                }
            };
            maps[number as usize].get_or_init(|| self.map(cells));
            number
        })
    }

    /// The distances with some more cells blocked.
    fn map(&self, cells: &[i32]) -> Map {
        let mut blocked = vec![false; self.rules.walls.len()];
        for &c in cells {
            blocked[c as usize] = true;
        }
        let get = |m: usize, targets: &[i32]| -> Distances {
            distances(self.rules, self.codec, m, targets, &blocked).into()
        };
        let critter = |(m, base): (usize, &Option<Field>)| {
            let base = base.as_ref()?;
            let goal = match &self.targets[m] {
                // An item that can still move is judged as if nothing were stuck: the stuck
                // ones are known by their cells only.
                Some(t) if m < self.rules.critters => get(m, t),
                _ => base.goal.clone(),
            };
            let (star, star_goal) = if base.star.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                to_stars(self.rules, self.codec, m, &goal, |from| get(m, &from))
            };
            Some(Field {
                goal,
                star,
                star_goal,
            })
        };
        self.base.iter().enumerate().map(critter).collect()
    }

    /// The bound for the object that has to be moved, if the room has one.
    pub fn contact(&self) -> Option<&Contact<'a>> {
        self.contact.as_ref()
    }

    /// Distance of one mover to its goal, for tests.
    pub fn part(&self, s: &State, m: usize) -> Option<u32> {
        let f = self.base[m].as_ref().filter(|_| s.placed >> m & 1 != 0)?;
        Some(f.goal[s.pos[m] as usize] as u32)
    }

    /// All distances added up. No bound: one move can bring several items closer.
    pub fn sum(&self, s: &State) -> u32 {
        bits(s.placed & (self.critters | self.items))
            .map(|m| self.base[m].as_ref().unwrap().goal[s.pos[m] as usize] as u32)
            .sum()
    }

    /// At least this many moves are needed; `NEVER` if the aim cannot be reached any more.
    /// The tag is the one of the state's layout, or 0 for a quick look.
    pub fn of(&self, s: &State, tag: u32) -> u32 {
        // Nobody has moved the marked object yet, or the room would be over.
        let (moves, map) = match &self.contact {
            None => (0, tag),
            Some(_) if tag == 0 || tag == DEAD => (1, tag),
            Some(contact) => {
                let make = || {
                    let stuck = self.items_stuck.find(self.rules, s);
                    (stuck, self.map_number(s, stuck))
                };
                match contact.of(s, tag, make) {
                    (Some(moves), map) => (moves, map),
                    (None, _) => return NEVER,
                }
            }
        };
        let fields = match &self.on_stuck {
            _ if map == DEAD => return NEVER,
            OnStuck::Walls { maps, .. } if map != 0 => maps[map as usize].get().unwrap(),
            _ => &self.base,
        };
        if self.keep & !s.stars != 0
            || self.needed & !s.placed != 0
            || (self.stay.iter()).any(|&(set, n)| (s.placed & set).count_ones() < n)
        {
            return NEVER;
        }
        let goal = |m: usize| fields[m].as_ref().unwrap().goal[s.pos[m] as usize] as u32;
        let mut sum = 0u32;
        let mut weaker = [0u32; 3];
        for m in bits(s.placed & self.alone) {
            let d = goal(m);
            if d == NEVER {
                return NEVER;
            }
            sum += d;
            for (w, set) in weaker.iter_mut().zip(self.weaker) {
                *w += d * (set >> m & 1) as u32;
            }
        }
        let mut base = sum.max(moves);
        for m in bits(s.placed & (self.critters | self.items) & !self.alone) {
            let d = goal(m);
            if d == NEVER {
                return NEVER;
            }
            base = base.max(d + weaker[self.need[m]]);
        }
        let mut worst = base;
        for star in bits(s.stars & self.collect) {
            let mut best = NEVER;
            for m in bits(s.placed & self.critters) {
                let f = fields[m].as_ref().unwrap();
                let there = f.star[star][s.pos[m] as usize] as u32;
                let back = f.star_goal[star] as u32;
                if there == NEVER || back == NEVER {
                    continue;
                }
                let others = if self.alone >> m & 1 != 0 {
                    sum - goal(m)
                } else {
                    weaker[self.need[m]]
                };
                best = best.min(base.max(others + there + back));
            }
            worst = worst.max(best);
        }
        worst
    }
}
