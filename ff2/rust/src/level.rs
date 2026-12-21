//! A room as exported by `ff2/tools/extract_levels.py`, and the enums of the game.

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Wall,
    Item,
    Critter,
}

/// The game's `EObjectWeight`. `None` marks starfish: they are never in the grid.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weight {
    None,
    Static,
    /// Holds its own place with the strength of the critter (fish, turtle).
    Swim,
    /// Rises in water (ice).
    Floating,
    /// Stays where it is in water, falls in the air (seaweed, snail).
    Neutral,
    Normal,
    Heavy,
}

impl Weight {
    /// Push strength needed to move it.
    pub fn force(self) -> i32 {
        match self {
            Weight::Floating | Weight::Normal => 1,
            Weight::Neutral => 0,
            Weight::Heavy => 2,
            Weight::None | Weight::Static | Weight::Swim => i32::MAX,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Species {
    SmallFish,
    BigFish,
    SmallCrab,
    BigCrab,
    Seahorse,
    SeaTurtle,
    Snail,
}

impl Species {
    /// Order in which the game numbers the critters of a room (10018b70).
    pub const ORDER: [Species; 7] = [
        Species::SmallFish,
        Species::BigFish,
        Species::SmallCrab,
        Species::BigCrab,
        Species::Seahorse,
        Species::SeaTurtle,
        Species::Snail,
    ];

    /// Swims (the game's class `cc_fish`, which includes seahorse and turtle).
    pub fn is_fish(self) -> bool {
        matches!(
            self,
            Species::SmallFish | Species::BigFish | Species::Seahorse | Species::SeaTurtle
        )
    }

    pub fn is_crab(self) -> bool {
        matches!(self, Species::SmallCrab | Species::BigCrab)
    }

    /// 10022ba0
    pub fn is_big(self) -> bool {
        matches!(
            self,
            Species::BigFish | Species::SeaTurtle | Species::BigCrab | Species::Snail
        )
    }

    /// Turtle, crabs and snail: things resting on them do not count as "held by a fish".
    pub fn is_hard(self) -> bool {
        self == Species::SeaTurtle || self.is_crab() || self == Species::Snail
    }

    /// How heavy a load the critter holds (10022bf0).
    pub fn strength(self) -> i32 {
        match self {
            Species::Seahorse => 1,
            _ if self.is_big() => 4,
            _ => 3,
        }
    }

    /// How heavy an object the critter pushes: 2 heavy, 1 normal and floating, 0 neutral.
    pub fn push(self) -> i32 {
        match self {
            Species::Seahorse => 0,
            _ if self.is_big() => 2,
            _ => 1,
        }
    }

    pub fn letter(self) -> char {
        match self {
            Species::SmallFish => 's',
            Species::BigFish => 'b',
            Species::SmallCrab => 'c',
            Species::BigCrab => 'k',
            Species::Seahorse => 'h',
            Species::SeaTurtle => 't',
            Species::Snail => 'n',
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    pub const ALL: [Dir; 4] = [Dir::Left, Dir::Right, Dir::Up, Dir::Down];

    pub fn dx(self) -> i32 {
        match self {
            Dir::Left => -1,
            Dir::Right => 1,
            _ => 0,
        }
    }

    pub fn dy(self) -> i32 {
        match self {
            Dir::Up => -1,
            Dir::Down => 1,
            _ => 0,
        }
    }

    pub fn opposite(self) -> Dir {
        match self {
            Dir::Left => Dir::Right,
            Dir::Right => Dir::Left,
            Dir::Up => Dir::Down,
            Dir::Down => Dir::Up,
        }
    }

    pub fn letter(self) -> char {
        match self {
            Dir::Left => 'L',
            Dir::Right => 'R',
            Dir::Up => 'U',
            Dir::Down => 'D',
        }
    }

    pub fn from_letter(c: char) -> Option<Dir> {
        Dir::ALL.into_iter().find(|d| d.letter() == c)
    }
}

/// Where a snail crawls: along the surface it sticks to, in the sense given by `look`
/// (tables 102e3f40 and 102e3f54).
pub fn snail_forward(look: Dir, stick: Dir) -> Dir {
    if look == Dir::Left {
        match stick {
            Dir::Left => Dir::Up,
            Dir::Right => Dir::Down,
            Dir::Up => Dir::Right,
            Dir::Down => Dir::Left,
        }
    } else {
        match stick {
            Dir::Left => Dir::Down,
            Dir::Right => Dir::Up,
            Dir::Up => Dir::Left,
            Dir::Down => Dir::Right,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    /// Every critter leaves the room.
    Standard,
    /// The marked objects leave the room.
    GetOut,
    /// A marked object gets moved by somebody else, or falls.
    Move,
    /// The marked objects stand inside the goal area.
    GetOnPlace,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Beam {
    pub x: i32,
    pub y: i32,
    pub dir: Dir,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Object {
    #[serde(default)]
    pub name: String,
    pub kind: Kind,
    pub weight: Weight,
    pub critter: Option<Species>,
    pub x: i32,
    pub y: i32,
    pub look: Option<Dir>,
    pub stick: Option<Dir>,
    #[serde(default)]
    pub dangerous: bool,
    #[serde(default)]
    pub goal: bool,
    #[serde(default)]
    pub beams: Vec<Beam>,
    pub shape: String,
    /// Filled cells of `shape` as (dx, dy).
    #[serde(skip)]
    pub cells: Vec<(i32, i32)>,
    #[serde(skip)]
    pub w: i32,
    #[serde(skip)]
    pub h: i32,
}

impl Object {
    pub fn is_star(&self) -> bool {
        self.weight == Weight::None
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Level {
    pub name: String,
    pub number: Option<u32>,
    pub title: Option<String>,
    pub title_cs: Option<String>,
    pub chapter: Option<String>,
    pub width: i32,
    pub height: i32,
    pub water_level: Option<i32>,
    pub goal: Goal,
    pub max_moves: Option<u32>,
    #[serde(default)]
    pub goal_cells: Vec<(i32, i32)>,
    pub objects: Vec<Object>,
    /// Object numbers of the critters in the game's numbering.
    #[serde(skip)]
    pub critters: Vec<usize>,
}

impl Level {
    pub fn parse(json: &str) -> Result<Level, String> {
        let mut level: Level = serde_json::from_str(json).map_err(|e| e.to_string())?;
        level.finish()?;
        Ok(level)
    }

    pub fn load(path: &Path) -> Result<Level, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Level::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Fill in the fields derived from the raw data.
    pub fn finish(&mut self) -> Result<(), String> {
        for (i, o) in self.objects.iter_mut().enumerate() {
            let rows: Vec<&str> = o.shape.split('\n').collect();
            o.h = rows.len() as i32;
            o.w = rows[0].len() as i32;
            o.cells.clear();
            for (y, row) in rows.iter().enumerate() {
                if row.len() as i32 != o.w {
                    return Err(format!("object {i}: ragged shape"));
                }
                for (x, c) in row.bytes().enumerate() {
                    match c {
                        b'X' => o.cells.push((x as i32, y as i32)),
                        b'.' => {}
                        _ => return Err(format!("object {i}: bad shape character")),
                    }
                }
            }
            if (o.kind == Kind::Critter) != o.critter.is_some() {
                return Err(format!("object {i}: critter without species"));
            }
            if o.critter.is_some() && o.cells.len() as i32 != o.w * o.h {
                return Err(format!("object {i}: critter is not a full rectangle"));
            }
            if o.critter.is_some() && o.look.is_none()
                || o.critter == Some(Species::Snail) && o.stick.is_none()
            {
                return Err(format!("object {i}: critter without direction"));
            }
        }
        self.critters = Species::ORDER
            .iter()
            .flat_map(|s| {
                let of = |(i, o): (usize, &Object)| (o.critter == Some(*s)).then_some(i);
                self.objects
                    .iter()
                    .enumerate()
                    .filter_map(of)
                    .collect::<Vec<_>>()
            })
            .collect();
        Ok(())
    }

    pub fn stars(&self) -> usize {
        self.objects.iter().filter(|o| o.is_star()).count()
    }
}

/// `ff2/` of this repository.
pub fn ff2_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// All exported rooms, campaign order first. Empty when the levels were not extracted.
pub fn load_all() -> Vec<Level> {
    let Ok(dir) = std::fs::read_dir(ff2_root().join("levels")) else {
        return Vec::new();
    };
    let mut out: Vec<Level> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter(|p| p.file_stem().is_some_and(|s| s != "map"))
        .map(|p| Level::load(&p).unwrap())
        .collect();
    out.sort_by_key(|l| (l.number.unwrap_or(u32::MAX), l.name.clone()));
    out
}
