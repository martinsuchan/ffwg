//! The rules one by one, on small rooms drawn in ASCII. Every test plays the moves in the
//! literal rules and in the fast physics; both must end in the drawn room.
//!
//! `#` wall, `*` star, `s` small fish, `b` big fish, `h` seahorse, `t` turtle, `c` small crab,
//! `k` big crab, `n` snail, `A`-`E` normal items, `H` `J` heavy, `F` `G` ice, `V` `W` neutral.
//! Moves: `sR` is the small fish to the right. All critters look left at first, and the snail
//! sits on the floor.

use ff2solve::codec::Codec;
use ff2solve::estimate::{Estimate, NEVER};
use ff2solve::keys;
use ff2solve::layers::{LayerOptions, LayerSearch};
use ff2solve::level::{Beam, Dir, Goal, Kind, Level, Object, Species, Weight};
use ff2solve::physics::{self, Rules};
use ff2solve::reference::{self, Outcome};
use ff2solve::search::{End, Finish, Options, Search};
use ff2solve::solution::{self, Free};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

fn object(letter: char, picture: &[Vec<char>]) -> Object {
    let mut cells = Vec::new();
    for (y, row) in picture.iter().enumerate() {
        let here = row.iter().enumerate().filter(|(_, c)| **c == letter);
        cells.extend(here.map(|(x, _)| (x as i32, y as i32)));
    }
    let x0 = cells.iter().map(|c| c.0).min().unwrap();
    let x1 = cells.iter().map(|c| c.0).max().unwrap();
    let (y0, y1) = (cells[0].1, cells.last().unwrap().1);
    let row = |y| {
        (x0..=x1)
            .map(|x| if cells.contains(&(x, y)) { 'X' } else { '.' })
            .collect::<String>()
    };
    let critter = match letter {
        's' => Some(Species::SmallFish),
        'b' => Some(Species::BigFish),
        'c' => Some(Species::SmallCrab),
        'k' => Some(Species::BigCrab),
        'h' => Some(Species::Seahorse),
        't' => Some(Species::SeaTurtle),
        'n' => Some(Species::Snail),
        _ => None,
    };
    let weight = match letter {
        '#' => Weight::Static,
        '*' => Weight::None,
        's' | 'b' | 'h' | 't' => Weight::Swim,
        'H' | 'J' | 'k' => Weight::Heavy,
        'F' | 'G' => Weight::Floating,
        'V' | 'W' | 'n' => Weight::Neutral,
        _ => Weight::Normal,
    };
    Object {
        name: letter.into(),
        kind: match critter {
            Some(_) => Kind::Critter,
            None if letter == '#' => Kind::Wall,
            None => Kind::Item,
        },
        weight,
        critter,
        x: x0,
        y: y0,
        look: critter.map(|_| Dir::Left),
        stick: (letter == 'n').then_some(Dir::Down),
        dangerous: false,
        goal: false,
        beams: Vec::new(),
        shape: (y0..=y1).map(row).collect::<Vec<_>>().join("\n"),
        cells: Vec::new(),
        w: 0,
        h: 0,
    }
}

fn rows(text: &str) -> Vec<Vec<char>> {
    let rows: Vec<Vec<char>> = text
        .split_whitespace()
        .map(|r| r.chars().collect())
        .collect();
    assert!(
        rows.iter().all(|r| r.len() == rows[0].len()),
        "ragged {text}"
    );
    rows
}

fn room(text: &str) -> Level {
    let picture = rows(text);
    let mut letters: Vec<char> = picture.concat();
    letters.sort_unstable();
    letters.dedup();
    letters.retain(|c| *c != '.');
    let mut level = Level {
        name: "test".into(),
        number: None,
        title: None,
        title_cs: None,
        chapter: None,
        width: picture[0].len() as i32,
        height: picture.len() as i32,
        water_level: None,
        goal: Goal::Standard,
        max_moves: None,
        goal_cells: Vec::new(),
        objects: letters.iter().map(|&c| object(c, &picture)).collect(),
        critters: Vec::new(),
    };
    level.finish().unwrap();
    level
}

impl Edit for Level {}
trait Edit: Into<Level> {
    /// Changes the object drawn with this letter.
    fn with(self, letter: char, change: impl Fn(&mut Object)) -> Level {
        let mut level: Level = self.into();
        let name = letter.to_string();
        change(level.objects.iter_mut().find(|o| o.name == name).unwrap());
        level
    }

    fn water(self, row: i32) -> Level {
        let mut level: Level = self.into();
        level.water_level = Some(row);
        level
    }

    fn goal(self, goal: Goal) -> Level {
        let mut level: Level = self.into();
        level.goal = goal;
        level
    }
}

fn draw(level: &Level, place: impl Fn(usize) -> Option<(i32, i32)>) -> String {
    let mut out = vec![vec!['.'; level.width as usize]; level.height as usize];
    // Stars first, so that other objects cover them.
    let mut order: Vec<usize> = (0..level.objects.len()).collect();
    order.sort_by_key(|&i| !level.objects[i].is_star());
    for i in order {
        let Some((x, y)) = place(i) else { continue };
        for &(dx, dy) in &level.objects[i].cells {
            let (x, y) = (x + dx, y + dy);
            if (0..level.width).contains(&x) && (0..level.height).contains(&y) {
                out[y as usize][x as usize] = level.objects[i].name.chars().next().unwrap();
            }
        }
    }
    let lines: Vec<String> = out.into_iter().map(String::from_iter).collect();
    lines.join("\n")
}

/// Plays the moves; all but the last must leave the room at rest.
fn play(level: &Level, moves: &str) -> (Outcome, String) {
    let rules = Rules::new(Arc::new(level.clone())).unwrap();
    let mut fast = physics::Room::new(&rules);
    let mut slow = reference::Room::new(level);
    let mut outcome = slow.outcome();
    assert_eq!(format!("{:?}", rules.start_outcome), format!("{outcome:?}"));
    let picture = |slow: &reference::Room| {
        draw(level, |i| {
            slow.body[i]
                .placed
                .then(|| (slow.body[i].x, slow.body[i].y))
        })
    };
    for (k, m) in moves.split_whitespace().enumerate() {
        assert_eq!(outcome, Outcome::Rest, "before move {} of {moves}", k + 1);
        let m: Vec<char> = m.chars().collect();
        let of = |&c: &usize| level.objects[c].name.starts_with(m[0]);
        let critter = level.critters.iter().position(of).unwrap();
        let dir = Dir::from_letter(m[1]).unwrap();
        outcome = slow.step(critter, dir);
        let got = fast.step(critter, dir);
        assert_eq!(format!("{got:?}"), format!("{outcome:?}"), "fast physics");
        if outcome == Outcome::Rest {
            let quick = draw(level, |i| {
                let m = rules.movers.iter().position(|m| m.object == i);
                let Some(m) = m else {
                    let star = level.objects[i].is_star();
                    let here = rules.cell(level.objects[i].x, level.objects[i].y);
                    let left = |k: usize| fast.state.stars >> k & 1 != 0;
                    let taken = rules.stars.iter().enumerate();
                    let gone = star && taken.clone().all(|(k, s)| s.cell != here || !left(k));
                    return (!gone).then_some((level.objects[i].x, level.objects[i].y));
                };
                let p = fast.state.pos[m];
                (fast.state.placed >> m & 1 != 0).then(|| (rules.x(p), rules.y(p)))
            });
            assert_eq!(quick, picture(&slow), "fast physics");
            fast.commit();
        }
    }
    // The search takes back every move it tries, the last one too.
    let before = fast.base().clone();
    fast.undo();
    let mut fresh = physics::Room::new(&rules);
    fresh.load(&before);
    assert!(
        fast.state == before && fast.grid() == fresh.grid(),
        "undo after {outcome:?}, {moves}"
    );
    (outcome, picture(&slow))
}

#[track_caller]
fn rest(level: &Level, moves: &str, after: &str) {
    let (outcome, picture) = play(level, moves);
    let after: Vec<String> = rows(after).into_iter().map(String::from_iter).collect();
    assert!(
        outcome == Outcome::Rest && picture == after.join("\n"),
        "{moves}: {outcome:?}\n{picture}"
    );
}

#[track_caller]
fn ends(level: &Level, moves: &str, expected: Outcome) {
    let (outcome, picture) = play(level, moves);
    assert!(outcome == expected, "{moves}: {outcome:?}\n{picture}");
}

/// Makes every move in every state of the room: the estimate must not drop by more than one, and
/// one move before the end it must be at most one. So it is never too high. The room must take
/// `shortest` moves with all stars, breadth first and by the exact search alike.
#[track_caller]
fn estimate_fits(level: &Level, shortest: u32) {
    let rules = Rules::new(Arc::new(level.clone())).unwrap();
    let codec = Codec::new(&rules).unwrap();
    let estimate = Estimate::new(&rules, &codec, true);
    let of = |s: &physics::State| estimate.of(s, estimate.tag(s));
    let mut room = physics::Room::new(&rules);
    let key = |s: &physics::State| {
        let mut layout = Vec::new();
        codec.layout(s, &mut layout);
        (layout, codec.critters(s))
    };
    let mut known = HashSet::from([key(&rules.start)]);
    let mut todo = VecDeque::from([(rules.start.clone(), 1)]);
    let mut solved = None;
    while let Some((s, moves)) = todo.pop_front() {
        let here = of(&s);
        room.load(&s);
        for c in 0..rules.critters {
            for d in Dir::ALL {
                room.results(c, d, |room, outcome| {
                    let left = match outcome {
                        physics::Outcome::Rest => {
                            if known.insert(key(&room.state)) {
                                todo.push_back((room.state.clone(), moves + 1));
                            }
                            of(&room.state)
                        }
                        physics::Outcome::Solved if room.state.stars == 0 => {
                            solved.get_or_insert(moves);
                            0
                        }
                        _ => NEVER,
                    };
                    assert!(
                        left == NEVER || here <= left + 1,
                        "{here}, but {left} after {c}{d:?} from {:?}, stars {:b}",
                        s.pos,
                        s.stars
                    );
                });
            }
        }
    }
    assert_eq!(solved, Some(shortest), "breadth first");
    let within = |max_moves| {
        let aim = Finish {
            estimate: &estimate,
            all_stars: true,
        };
        let options = Options {
            max_moves,
            ..Options::default()
        };
        Search::new(&rules, &codec, &aim).run(&rules.start, &options)
    };
    assert_eq!(within(shortest - 1).end, End::Exhausted);
    let r = within(shortest);
    assert!(
        matches!(&r.end, End::Found(m) if m.len() == shortest as usize),
        "{:?}, at least {}",
        r.end,
        r.bound
    );
}

use Outcome::{Blocked, Lost, Solved};

#[test]
fn small_fish_pushes_normal_but_not_heavy_items() {
    let r = room("######## #sssA..# ########");
    rest(&r, "sR", "######## #.sssA.# ########");
    ends(&room("######## #sssH..# ########"), "sR", Blocked);
}

#[test]
fn big_fish_pushes_heavy_items_and_several_at_once() {
    let r = room("########## #........# #bbbb....# #bbbbHA..# ##########");
    rest(
        &r,
        "bR",
        "########## #........# #.bbbb...# #.bbbbHA.# ##########",
    );
}

#[test]
fn seahorse_pushes_only_neutral_items() {
    rest(
        &room("###### #h...# #hV..# ######"),
        "hR",
        "###### #.h..# #.hV.# ######",
    );
    ends(&room("###### #h...# #hA..# ######"), "hR", Blocked);
}

#[test]
fn crabs_can_be_pushed_by_their_weight_but_fish_cannot() {
    ends(
        &room("########## #........# #bbbb....# #bbbbsss.# ##########"),
        "bR",
        Blocked,
    );
    rest(
        &room("######## #ssscc.# ########"),
        "sR",
        "######## #.ssscc# ########",
    );
    rest(
        &room(
            "######### #bbbbkkk.# #bbbbkkk.# #########"
                .replace("k.#", "k.")
                .as_str(),
        ),
        "bR",
        "######### #.bbbbkkk #.bbbbkkk #########",
    );
    ends(
        &room("######### #...kkk.# #ssskkk.# #########"),
        "sR",
        Blocked,
    );
}

#[test]
fn turning_is_free_and_not_a_move() {
    // The fish looks left; one counted move takes it one cell to the right.
    let r = room("###### #sss.# ######");
    let mut slow = reference::Room::new(&r);
    assert_eq!(slow.step(0, Dir::Right), Outcome::Rest);
    assert_eq!(slow.moves, 1);
    rest(&r, "sR", "###### #.sss# ######");
}

#[test]
fn items_fall_when_the_support_moves_away() {
    let r = room("####### #..A..# #sss..# #.....# #######");
    rest(&r, "sD", "####### #.....# #..A..# #sss..# #######");
    let r = room("####### #A....# #sss..# #.....# #######");
    rest(&r, "sR", "####### #.....# #.sss.# #A....# #######");
}

#[test]
fn small_critter_under_a_falling_item_dies() {
    let r = room("####### #A....# #bbbb.# #bbbb.# #.....# #sss..# #######");
    ends(&r, "bR", Lost);
    // What lies on it already is held when another support goes away.
    let r = room("############ #.AAAA.....# #bbbbsss...# #bbbb......# #..........# ############");
    rest(
        &r,
        "bD",
        "############ #.AAAA.....# #....sss...# #bbbb......# #bbbb......# ############",
    );
}

#[test]
fn big_fish_holds_what_rests_on_it_but_dies_under_what_falls() {
    let held = room("####### #.H...# #bbbb.# #bbbb.# #.....# #######");
    rest(
        &held,
        "bD",
        "####### #.....# #.H...# #bbbb.# #bbbb.# #######",
    );
    // The small fish lets go of A two rows above the big one.
    let r = room("######### #A......# #sss....# #.......# #bbbb...# #bbbb...# #########");
    ends(&r, "sR", Lost);
}

#[test]
fn turtle_and_big_crab_survive_falling_items() {
    let r = room("######## #A.....# #sss...# #......# #ttttt.# #ttttt.# #ttttt.# ########");
    rest(
        &r,
        "sR",
        "######## #......# #.sss..# #A.....# #ttttt.# #ttttt.# #ttttt.# ########",
    );
    let r = room("######## #A.....# #sss...# #......# #kkk...# #kkk...# ########");
    rest(
        &r,
        "sR",
        "######## #......# #.sss..# #A.....# #kkk...# #kkk...# ########",
    );
}

#[test]
fn small_fish_cannot_hold_heavy_items() {
    // Pushed over the small fish by the big one.
    let r = room("############ #bbbb......# #bbbbH.....# ######sss..# ############");
    ends(&r, "bR", Lost);
    let r = room("############ #bbbb......# #bbbbA.....# ######sss..# ############");
    rest(
        &r,
        "bR",
        "############ #.bbbb.....# #.bbbbA....# ######sss..# ############",
    );
}

#[test]
fn seahorse_holds_only_neutral_items() {
    ends(
        &room("######## #sssA..# #####h.# #....h.# ########"),
        "sR",
        Lost,
    );
    rest(
        &room("######## #sssV..# #####h.# #....h.# ########"),
        "sR",
        "######## #.sssV.# #####h.# #....h.# ########",
    );
}

#[test]
fn crabs_walk_fall_and_do_not_swim() {
    let r = room("####### #cc...# ###...# ###...# #######");
    ends(&r, "cU", Blocked);
    ends(&r, "cD", Blocked);
    rest(&r, "cR", "####### #.cc..# ###...# ###...# #######");
    rest(&r, "cR cR", "####### #.....# ###...# ###cc.# #######");
}

#[test]
fn crab_steps_up_and_down() {
    let r = room("####### #.....# #cc...# ###.### #######");
    let up = room("####### #.....# #cc...# ####..# #######");
    rest(&up, "cR", "####### #.....# #.cc..# ####..# #######");
    ends(&room("###### #....# #cc#.# ######"), "cR", Outcome::Rest);
    rest(
        &room("###### #....# #cc#.# ######"),
        "cR",
        "###### #.cc.# #..#.# ######",
    );
    rest(
        &room("###### #cc..# ###..# ###..# ######"),
        "cR cR",
        "###### #....# ###..# ###cc# ######",
    );
    rest(
        &room("###### #cc..# ###..# ###### ######"),
        "cR cR",
        "###### #....# ###cc# ###### ######",
    );
    // Two cells are too high.
    ends(&room("###### #....# #..#.# #cc#.# ######"), "cR", Blocked);
    // Across a gap narrower than itself.
    rest(&r, "cR cR cR", "####### #.....# #...cc# ###.### #######");
}

#[test]
fn crab_lifts_its_load_when_stepping_up() {
    let r = room("####### #.....# #AA...# #cc#..# #######");
    rest(&r, "cR", "####### #AA...# #.cc..# #..#..# #######");
}

#[test]
fn crab_falls_out_and_takes_a_star_by_itself() {
    // The first step brings the crab partly outside. It leaves by itself, and as it does it takes
    // the star. The estimate counted these steps as moves.
    estimate_fits(&room("...... ...kkk ...kkk ...... ....#*"), 1);
    estimate_fits(&room("....... ...kkk. ...kkk. ....... .....#*"), 2);
    estimate_fits(&room("....... .kkk... .kkk... ...#.#*"), 4);
}

#[test]
fn crab_takes_a_star_while_rising_onto_a_step() {
    // The star is above the crab, not where the crab ends. One move takes both, which the
    // estimate once counted as two.
    let r = room("####### ...*..# .#.cc.# #######");
    rest(&r, "cL cL", "####### .cc...# .#....# #######");
    estimate_fits(&r, 4);
    // The same with a star that only the load touches. It falls back behind the crab.
    let r = room("######## ...*...# ...cc..# .#.kk..# ########");
    rest(&r, "kL kL", "######## .......# .kk....# .#.cc..# ########");
    estimate_fits(&r, 8);
}

/// A room where `A`, `H` or `G` has to be moved: the estimate at the start must be `bound`, and
/// fit everywhere else.
#[track_caller]
fn moving_takes(marked: char, picture: &str, bound: u32, shortest: u32) {
    let level = room(picture)
        .with(marked, |o| o.goal = true)
        .goal(Goal::Move);
    let rules = Rules::new(Arc::new(level.clone())).unwrap();
    let codec = Codec::new(&rules).unwrap();
    let estimate = Estimate::new(&rules, &codec, true);
    let start = estimate.of(&rules.start, estimate.tag(&rules.start));
    assert_eq!(start, bound, "estimate at the start");
    if bound != NEVER {
        estimate_fits(&level, shortest);
    }
}

#[test]
fn estimate_for_an_object_to_be_moved() {
    // Three moves to get there, the next one pushes.
    moving_takes('A', "########## #sss...A.# ##########", 4, 4);
    // It is enough to push one of a row. A small fish does not push a row with a heavy item,
    // but a big one does.
    moving_takes('A', "########### #sss..BBA.# ###########", 3, 3);
    let row = "############ #bbbb......# #bbbb...BHA# #.......#### #sss....#### ############";
    moving_takes('A', row, NEVER, 0);
    let row = "############# #bbbb.......# #bbbb...BHA.# #.......###.# #sss....###.# #############";
    moving_takes('A', row, 4, 4);
    // An item in between first has to come closer, which its own moves count for.
    moving_takes('A', "############ #sss..B..A.# ############", 4, 5);
    // What lies on something is held by the fish that pushes that away, and falls when the
    // fish leaves.
    moving_takes('A', "########## #......A.# #sss...B.# ##########", 4, 5);
    // Held by a fish, it may move at once.
    moving_takes('A', "####### #..A..# #.sss.# #.....# #######", 1, 1);
    // A big crab presses ice down as soon as it stands on nothing else.
    let ice = "############ #kkk....#### #kkk....#### ####GGGGGG.# ####.......# ############";
    moving_takes('G', ice, 3, 3);
    // A small crab does not push a heavy item, but it may stand between the item and a big fish.
    let crab = "############ #bbbb......# #bbbb.cc.H.# ############";
    moving_takes('H', crab, 1, 3);
    // Pushed off the edge, an item falls on the ice and presses it down, all in one move.
    let edge = "############# #bbbb.......# #bbbb..H....# ########....# ########..### \
                ########GGG.# ########....# #############";
    moving_takes('G', edge, 3, 3);
    // With a star on the other side, the larger of both bounds counts.
    moving_takes('A', "########### #*.sss..A.# ###########", 3, 7);
    // Walled in for good.
    moving_takes('A', "######### #sss..#A# #########", NEVER, 0);
}

#[test]
fn what_lies_on_a_crab_stays_when_the_crab_walks() {
    let r = room("######## #AA....# #cc....# ########");
    rest(&r, "cR", "######## #AA....# #.cc...# ########");
    rest(&r, "cR cR", "######## #......# #AAcc..# ########");
}

#[test]
fn snail_crawls_around() {
    let r = room("###### #....# #n...# ######");
    rest(&r, "nR nR nR", "###### #....# #...n# ######");
    // At the wall it turns in the corner first, then climbs.
    rest(&r, "nL nL", "###### #n...# #....# ######");
    // Outer corner: around the edge in one move.
    let r = room("####### #..n..# #..#..# #.....# #######");
    rest(&r, "nR", "####### #.....# #..#n.# #.....# #######");
}

#[test]
fn snail_goes_around_a_corner_next_to_danger_unharmed() {
    // A bug of the game (ff2/docs/game-bugs.md): the snail passes the corner cell, next to the
    // dangerous A, but only the cell where it stops is checked. A run the game accepted uses it.
    let deadly = |r: Level| {
        r.with('A', |o| {
            o.weight = Weight::Static;
            o.dangerous = true;
        })
    };
    let r = deadly(room("####### #..n.A# #..#..# #.....# #######"));
    rest(&r, "nR", "####### #....A# #..#n.# #.....# #######");
    // Stopping next to A kills, as it does any critter but a turtle.
    ends(&deadly(room("###### #n.A.# ######")), "nR", Lost);
}

#[test]
fn snail_goes_with_the_item_it_sits_on() {
    let r = room("######## #...n..# #sssA..# ########");
    rest(&r, "sR", "######## #....n.# #.sssA.# ########");
}

#[test]
fn ice_rises_and_is_held_down() {
    let r = room("###### #....# #sss.# #F...# ######");
    rest(&r, "sR", "###### #F...# #.sss# #....# ######");
    let r = room("###### #....# #...F# #sssA# ######");
    rest(&r, "", "###### #...F# #....# #sssA# ######");
}

#[test]
fn snail_falls_out_of_the_room_with_its_item() {
    // The snail crawls up onto the lower cell of A, and A slides off the wall with it. When both
    // are partly outside, the snail takes one more step by itself, along A and not downward.
    let r = room("........... ........... ........... .....A..... ....A...... ........... ....n...... .....#.....")
        .with('n', |o| o.stick = Some(Dir::Right));
    ends(&r, "nR", Outcome::Rest);
    // Here the item is under the snail and the turtle, and the first way counts for the grid too:
    // the snail and H overlap for a while.
    let r =
        room("....... ..H..t. ...Hn.. ....... ...#...").with('n', |o| o.stick = Some(Dir::Left));
    ends(&r, "tL tL tL tL tD nR tR nL", Outcome::Rest);
}

#[test]
fn a_snail_can_be_turned_before_it_falls_out() {
    // The last step of the snail by itself goes the way it looks. The player can turn it before
    // for free, so both ways count, and the shortest solution here needs the snail turned before
    // the third move. The solution does not say so; the replay finds it, and the keys have it.
    let r = room("........ ......A. ....nA#. .....s..").with('n', |o| o.stick = Some(Dir::Right));
    estimate_fits(&r, 4);
    let moves = solution::parse("0R 1L 0LD").unwrap();
    let (room, turns) = solution::replay(&r, &moves).unwrap();
    assert_eq!(room.stars_left(), 0);
    assert_eq!(turns, [vec![], vec![], vec![Free::Turn(1)], vec![]]);
    let mut slow = reference::Room::new(&r);
    let plain: Vec<Outcome> = moves
        .iter()
        .map(|&(c, d)| slow.step(c as usize, d))
        .collect();
    assert_ne!(plain.last(), Some(&Solved), "no turn is needed");
    // Small fish, snail, small fish: the snail's row is its move and then the turn.
    let rows = keys::rows(&r, &moves).unwrap();
    let keys: String = rows.iter().map(|row| row.key).collect();
    let snail: Vec<bool> = rows[1].presses.iter().map(|p| p.turn).collect();
    assert_eq!((keys.as_str(), snail), ("171", vec![false, true]));
}

#[test]
fn a_solution_that_needs_a_turn_by_hand_does_not_play_back() {
    // The snail falls out of the room behind A if it looks to the right. Else the player has to
    // turn it first, which the game neither counts nor stores, so its playback fails.
    let look = |look: Dir| {
        room("........ ......A. .....A#. .....ns.").with('n', |o| {
            o.stick = Some(Dir::Up);
            o.look = Some(look);
        })
    };
    let shortest = |rules: Rules| {
        let codec = Codec::new(&rules).unwrap();
        let estimate = Estimate::new(&rules, &codec, true);
        let aim = Finish {
            estimate: &estimate,
            all_stars: true,
        };
        let a = Search::new(&rules, &codec, &aim).run(&rules.start, &Options::default());
        let options = LayerOptions {
            max_moves: 12,
            ..LayerOptions::default()
        };
        let layers = LayerSearch::new(&rules, &codec, options).unwrap();
        let b = layers.run(&rules.start, &aim).report;
        [a.end, b.end].map(|end| match end {
            End::Found(moves) => moves,
            end => panic!("{end:?}"),
        })
    };
    // The usual rules try both looks. Their solution is a bound, and where it does not play back,
    // the strict ones find one that does.
    for (dir, usual, strict) in [(Dir::Right, 2, 2), (Dir::Left, 2, 6)] {
        let r = look(dir);
        let level = Arc::new(r.clone());
        for moves in shortest(Rules::new(level.clone()).unwrap()) {
            assert_eq!(moves.len(), usual);
            assert!(solution::verify_uncounted(&r, &moves).is_ok());
            assert_eq!(solution::verify(&r, &moves).is_ok(), usual == strict);
        }
        for moves in shortest(Rules::strict(level).unwrap()) {
            assert_eq!(moves.len(), strict);
            assert!(solution::verify(&r, &moves).is_ok());
        }
    }
}

#[test]
fn neutral_items_float_in_place() {
    let r = room("####### #....V# #.....# #sss..# #######");
    rest(&r, "sR", "####### #....V# #.....# #.sss.# #######");
}

#[test]
fn fish_stay_in_the_water() {
    let r = room("####### #.....# #.....# #sss..# #.....# #######").water(1);
    rest(&r, "sU", "####### #.....# #sss..# #.....# #.....# #######");
    ends(&r, "sU sU", Blocked);
}

#[test]
fn in_the_air_everything_falls_and_only_normal_items_sink() {
    let r = room("####### #F.V.A# #.....# #.....# #sss..# #######").water(2);
    rest(&r, "", "####### #.....# #F.V..# #.....# #sss.A# #######");
}

#[test]
fn any_critter_collects_stars_and_items_do_not() {
    let r = room("######## #sss*..# ########");
    rest(&r, "sR", "######## #.sss..# ########");
    // A falls through the star, which stays.
    let r = room("####### #sssA.# #####*# #####.# #######");
    rest(&r, "sR", "####### #.sss.# #####*# #####A# #######");
}

#[test]
fn touching_a_dangerous_item_kills_all_but_turtles() {
    let deadly = |r: Level| r.with('A', |o| o.dangerous = true);
    ends(&deadly(room("######## #sss.A.# ########")), "sR", Lost);
    let r = deadly(room("######### #ttttt..# #ttttt..# #ttttt.A# #########"));
    rest(
        &r,
        "tR",
        "######### #.ttttt.# #.ttttt.# #.tttttA# #########",
    );
}

#[test]
fn a_beam_kills_unless_something_stands_in_it() {
    let beam = |r: Level| {
        r.with('A', |o| {
            o.weight = Weight::Static;
            o.beams = vec![Beam {
                x: 0,
                y: 0,
                dir: Dir::Left,
            }]
        })
    };
    ends(
        &beam(room("######## #.....A# #sss...# ########")),
        "sU",
        Lost,
    );
    let wall = |o: &mut Object| o.weight = Weight::Static;
    let r = beam(room("######## #...B.A# #sss...# ########")).with('B', wall);
    rest(&r, "sU", "######## #sssB.A# #......# ########");
    let r = beam(room(
        "######### #......A# #ttttt..# #ttttt..# #ttttt..# #########",
    ));
    rest(
        &r,
        "tU",
        "######### #ttttt.A# #ttttt..# #ttttt..# #.......# #########",
    );
}

#[test]
fn critters_leave_through_holes_by_themselves() {
    let r = room("####### #..sss. #.....# #######");
    ends(&r, "sR", Outcome::Rest);
    ends(&r, "sR sR", Solved);
    let r = room("######## #..sss.. #bbbb..# #bbbb..# ########");
    rest(
        &r,
        "sR sR sR",
        "######## #....... #bbbb..# #bbbb..# ########",
    );
}

#[test]
fn other_goals() {
    let marked = |o: &mut Object| o.goal = true;
    let r = room("######## #sssA..# ########")
        .with('A', marked)
        .goal(Goal::Move);
    ends(&r, "sR", Solved);
    let mut r = room("######## #sssA..# ########")
        .with('A', marked)
        .goal(Goal::GetOnPlace);
    r.goal_cells = vec![(6, 1)];
    ends(&r, "sR", Outcome::Rest);
    ends(&r, "sR sR", Solved);
    let r = room("####### #sssA.. #######")
        .with('A', marked)
        .goal(Goal::GetOut);
    ends(&r, "sR sR", Outcome::Rest);
    ends(&r, "sR sR sR", Solved);
}

#[test]
fn the_move_limit_ends_the_room() {
    // Only in the literal rules; a search keeps to the limit by itself.
    let mut r = room("######## #sssA..# ########")
        .with('A', |o| o.goal = true)
        .goal(Goal::GetOnPlace);
    r.goal_cells = vec![(6, 1)];
    for (limit, expected) in [(1, vec![Lost]), (2, vec![Outcome::Rest, Solved])] {
        r.max_moves = Some(limit);
        let mut slow = reference::Room::new(&r);
        for e in expected {
            assert_eq!(slow.step(0, Dir::Right), e);
        }
    }
}

#[test]
fn a_fall_onto_a_load_of_the_big_fish_kills_it_and_can_be_taken_back() {
    // A hangs on the snail stuck to H, and H stands on the big fish. The crab loses the small
    // fish under it and falls onto A: A, the snail and H go down together, and H ends up in a
    // cell of the dying big fish. Taking the move back must give the fish that cell again
    // (`play` checks it after every test); the search does that after every fatal move.
    let r = room("########## #......cc# #....sss.# #........# #...HAAA.# #...Hn...# #bbbb....# #bbbb....# ##########")
        .with('n', |o| o.stick = Some(Dir::Left));
    ends(&r, "sL", Lost);
}

#[test]
fn a_load_can_sink_into_a_big_fish_and_stay_there() {
    // A is held by the big fish (one cell on its back) and by the snail stuck to A's column,
    // which carries the crab. When the snail crawls down, A goes down a row and one of its
    // cells ends up inside the big fish, which survives. The game draws such cells as the
    // object that comes later in the room (`play` replays both ports and undoes the last move).
    let r = room("############# #...........# #....A....A.# #.bbbb.cc...# #.bbbb..nA..# #...sss..A..# #...........# #############")
        .with('n', |o| o.stick = Some(Dir::Right));
    // The big fish swims out and leaves A where it is.
    rest(
        &r,
        "nL bL",
        "############# #...........# #...........# #bbbbA....A.# #bbbb.......# #...sssccA..# #.......nA..# #############",
    );
    // The small fish pushes the crab, and with it A, the snail and A's cell in the big fish.
    rest(
        &r,
        "nL sR",
        "############# #...........# #...........# #.bbbbA....A# #.bbbb......# #....sssccA.# #........nA.# #############",
    );
}

/// The same room with A drawn elsewhere, also over others.
fn with_item(level: Level, picture: &str) -> Level {
    let mut level = level.with('A', |o| *o = object('A', &rows(picture)));
    level.finish().unwrap();
    level
}

#[test]
fn an_item_hidden_by_a_fish_falls_into_the_wall_below() {
    // The wall does not find A in the cells above it, so nothing holds A. Once it has sunk in, the
    // wall below it does.
    let r = room("......A .bbbb.. ####### #######");
    let r = with_item(r, "....... ....A.. ....... .......");
    rest(&r, "bL", "....... bbbb... ####A## #######");
    // Below the room a wall goes on, but nothing rests on that part.
    let r = room("......A .bbbb.. #######");
    let r = with_item(r, "....... ....A.. .......");
    rest(&r, "bL", "....... bbbb... #######");
}

#[test]
fn what_a_fish_leaves_behind_is_lost_from_the_grid() {
    // The fish swims away and takes the cell it shared with A along: s swims into it.
    let r = room("....s..A ........ .bbbb... ########");
    let r = with_item(r, "........ ........ ....AA.. ........");
    rest(&r, "bL", "....s... ........ bbbbAA.. ########");
    rest(&r, "bL sD sD", "........ ........ bbbbsA.. ########");
    // A crab that cannot step up makes the game draw the room anew, which costs no move, and A is
    // whole again. So the same move has two results.
    let r = room("....s..# A......# .bbbb.c# ########");
    let r = with_item(r, "........ ........ ....AA.. ........");
    let rules = Rules::with_uncounted(Arc::new(r.clone())).unwrap();
    let mut fast = physics::Room::new(&rules);
    let number = |c: char| {
        let mut all = r.critters.iter();
        let named = |&i: &usize| r.objects[i].name.starts_with(c);
        all.position(named).unwrap()
    };
    for (c, d) in [('b', Dir::Left), ('s', Dir::Down)] {
        assert_eq!(fast.step(number(c), d), Outcome::Rest);
        fast.commit();
    }
    let mut results = Vec::new();
    fast.results(number('s'), Dir::Down, |_, o| results.push(o));
    assert_eq!(results, [Outcome::Rest, Outcome::Blocked]);
}

#[test]
fn a_fish_lost_from_the_grid_takes_a_star_once_it_is_drawn_again() {
    // A hides s, which stands on a star. When b pushes A up, the cell is empty in the grid.
    let mut r = room("*......# ...s...# A.b...c# ########");
    let a = r.objects.iter().position(|o| o.name == "A").unwrap();
    let mut a = r.objects.remove(a);
    (a.shape, a.x, a.y) = ("XX".into(), 2, 1);
    r.objects.push(a);
    let star = r.objects.iter_mut().find(|o| o.is_star()).unwrap();
    (star.x, star.y) = (3, 1);
    r.finish().unwrap();
    let rules = Rules::with_uncounted(Arc::new(r.clone())).unwrap();
    let mut fast = physics::Room::new(&rules);
    let number = |c: &str| {
        let mut all = r.critters.iter();
        all.position(|&i| r.objects[i].name == c).unwrap()
    };
    assert_eq!(fast.step(number("b"), Dir::Up), Outcome::Rest);
    fast.commit();
    // The crab's step in vain makes the game draw s again, and a turn of a fish lets it take the
    // star, though nothing moves. Else it swims away from the star.
    let mut stars = Vec::new();
    fast.results(number("s"), Dir::Right, |room, o| {
        assert_eq!(o, Outcome::Rest);
        stars.push(room.base().stars.count_ones() - room.state.stars.count_ones());
    });
    assert_eq!(stars, [0, 0, 1]);
    let moves = [(number("b"), Dir::Up), (number("s"), Dir::Right)];
    let mut slow = reference::Room::new(&r);
    slow.step(moves[0].0, moves[0].1);
    let ways = solution::free_ways(&slow, moves[1].0, moves[1].1);
    let taken = ways.into_iter().map(|(_, mut room)| {
        room.step(moves[1].0, moves[1].1);
        r.stars() - room.stars_left()
    });
    assert_eq!(taken.collect::<Vec<_>>(), [0, 0, 1]);
}
