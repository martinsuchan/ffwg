//! Port of `Level.cs`.

use crate::enums::{Dir, GoalKind, Weight};
use crate::error::{Error, Result};
use crate::level_data::{LevelJson, ModelJson};
use crate::model_state::{ModelDef, UnitDef};
use crate::shape::Shape;

/// legacy ModelFactory::createUnit()'s recorded-move symbols: lowercase for
/// fish_small, uppercase for fish_big. See docs/021 - this is also the flat
/// string format legacy/solution/*.lua's saved_moves uses.
const SMALL_FISH_SYMBOLS: [char; 4] = ['u', 'd', 'l', 'r'];

const BIG_FISH_SYMBOLS: [char; 4] = ['U', 'D', 'L', 'R'];

/// An immutable, parsed level: shapes, weights, goals and fish control symbols,
/// built once from a [`LevelJson`] and shared by every Room (and every search
/// thread) that plays it. Build it with [`Level::build`]; the fields are public
/// for read access (search and tests index them directly, like C#'s arrays) but
/// must be treated as immutable - they are derived from each other.
///
/// Absorbs legacy/src/level/ModelFactory.cpp (web/src/game/ModelFactory.ts) -
/// the kind -> (weight, power, alive) table, the output_* plug items, and the
/// per-fish move symbols.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    pub name: String,

    pub width: i32,

    pub height: i32,

    /// Real models, in the order the level declared them (index 0 is the room's
    /// wall shape), followed by the border model at [`Level::border_index`].
    pub models: Box<[ModelDef]>,

    /// The driveable fish, in model order. Each unit's four symbols in
    /// up/down/left/right order are the search's successor order.
    pub units: Box<[UnitDef]>,

    /// Models whose state can ever change - everything a search's state key has
    /// to carry. A model is excluded only when it provably cannot move, die or
    /// leave:
    /// - not alive, so it can never die or turn;
    /// - FIXED weight, so no fish can push it - `Rules::canDir()` needs
    ///   `power >= weight` and the strongest fish is only HEAVY;
    /// - no goal_out/goal_escape, so it is never walked out through the
    ///   border (which is the one path that moves a FIXED model);
    /// - not an output_* plug, which starts FIXED but turns into a normal
    ///   LIGHT item once its capacity is spent (windoze's spuntik).
    ///
    /// In practice this drops each level's room-shape model, and any scenery
    /// welded to it. Ascending; never contains the border.
    pub mutable_models: Box<[usize]>,
}

impl Level {
    /// Index of the shared border model. Unlike the browser port (which keeps a
    /// separate Cube with index -1), the border lives at the end of the model
    /// arrays here so every recursive rule can walk into it without a special
    /// case; loops over "the room's models" run `0..model_count()` and so skip
    /// it, exactly like the original's Room::m_models.
    #[inline(always)]
    pub fn border_index(&self) -> usize {
        self.models.len() - 1
    }

    /// Real models only (the border excluded).
    #[inline(always)]
    pub fn model_count(&self) -> usize {
        self.models.len() - 1
    }

    /// Builds the level: one [`ModelDef`] per JSON model (same order), the
    /// border appended last, a [`UnitDef`] per fish. Errors (C#
    /// `InvalidDataException`) on a bad shape, an unknown kind
    /// (`"unknown model kind: <kind>"`), an unknown output direction or a
    /// malformed extra-fish kind.
    pub fn build(json: &LevelJson) -> Result<Level> {
        let mut models = Vec::with_capacity(json.models.len() + 1);
        let mut units = Vec::with_capacity(4);

        for (i, m) in json.models.iter().enumerate() {
            models.push(create_model(m)?);
            if let Some(unit) = try_create_unit(i, &m.kind)? {
                units.push(unit);
            }
        }

        // legacy ModelFactory::createBorder() - a single FIXED, not-alive cell
        // parked out of bounds at (-1,-1). Every out-of-bounds probe resolves to
        // it ("border is as wall"), and its own probes resolve back to itself,
        // which is what makes getPlacedResist's "skip myself" rule terminate the
        // recursion there.
        models.push(ModelDef {
            kind: "border".to_string(),
            shape: Shape::new("X\n")?,
            weight: Weight::Fixed,
            power: Weight::None,
            is_alive: false,
            goal: GoalKind::No,
            is_left: true,
            x: -1,
            y: -1,
            out_dir: Dir::No,
            out_capacity: 0,
        });

        let mutable_models = models[..models.len() - 1]
            .iter()
            .enumerate()
            .filter(|(_, def)| {
                let immovable = !def.is_alive
                    && def.weight >= Weight::Fixed
                    && !matches!(def.goal, GoalKind::Out | GoalKind::Escape)
                    && def.out_dir == Dir::No;
                !immovable
            })
            .map(|(i, _)| i)
            .collect();

        Ok(Level {
            name: json.name.clone(),
            width: json.width,
            height: json.height,
            models: models.into_boxed_slice(),
            units: units.into_boxed_slice(),
            mutable_models,
        })
    }
}

fn create_model(m: &ModelJson) -> Result<ModelDef> {
    let shape = Shape::new(&m.shape)?;
    let goal = parse_goal(&m.goal);

    if m.kind.starts_with("output_") {
        // legacy ModelFactory::createOutputItem: a FIXED cube with a one-way
        // exit direction. windoze's spuntik is the only one in the game.
        return Ok(ModelDef {
            kind: m.kind.clone(),
            shape,
            weight: Weight::Fixed,
            power: Weight::None,
            is_alive: false,
            goal,
            is_left: m.is_left,
            // C# `(short)m.X`: an unchecked, truncating cast.
            x: m.x as i16,
            y: m.y as i16,
            out_dir: parse_out_dir(&m.kind)?,
            out_capacity: 2,
        });
    }

    let (weight, power, is_alive) = create_params(&m.kind)?;
    Ok(ModelDef {
        kind: m.kind.clone(),
        shape,
        weight,
        power,
        is_alive,
        goal,
        is_left: m.is_left,
        x: m.x as i16,
        y: m.y as i16,
        out_dir: Dir::No,
        out_capacity: 0,
    })
}

/// Port of legacy ModelFactory::createParams(): (weight, power, alive).
fn create_params(kind: &str) -> Result<(Weight, Weight, bool)> {
    Ok(match kind {
        "fish_small" => (Weight::Light, Weight::Light, true),
        "fish_big" => (Weight::Light, Weight::Heavy, true),
        "item_light" => (Weight::Light, Weight::None, false),
        "item_heavy" => (Weight::Heavy, Weight::None, false),
        "item_fixed" => (Weight::Fixed, Weight::None, false),
        // windoze's "old couple" - a second pair of fish in the bonus window.
        _ if kind.starts_with("fish_extra") => (Weight::Light, Weight::Light, true),
        _ if kind.starts_with("fish_EXTRA") => (Weight::Light, Weight::Heavy, true),
        _ => return Err(Error::invalid_data(format!("unknown model kind: {kind}"))),
    })
}

fn parse_out_dir(kind: &str) -> Result<Dir> {
    Ok(match kind {
        "output_left" => Dir::Left,
        "output_right" => Dir::Right,
        "output_up" => Dir::Up,
        "output_down" => Dir::Down,
        _ => return Err(Error::invalid_data(format!("unknown output dir: {kind}"))),
    })
}

fn parse_goal(goal: &str) -> GoalKind {
    match goal {
        "goal_out" => GoalKind::Out,
        "goal_escape" => GoalKind::Escape,
        "goal_alive" => GoalKind::Alive,
        _ => GoalKind::No,
    }
}

fn try_create_unit(index: usize, kind: &str) -> Result<Option<UnitDef>> {
    let symbols: [char; 4] = if kind == "fish_small" {
        SMALL_FISH_SYMBOLS
    } else if kind == "fish_big" {
        BIG_FISH_SYMBOLS
    } else if kind.starts_with("fish_extra") || kind.starts_with("fish_EXTRA") {
        // legacy ModelFactory::parseExtraControlSym: the four symbols are
        // encoded in the kind string itself ("fish_extra-UDLR").
        const PREFIX_LEN: usize = 11; // "fish_extra-"
        let chars: Vec<char> = kind.chars().collect();
        if chars.len() != PREFIX_LEN + 4 {
            return Err(Error::invalid_data(format!("extra fish kind must specify 4 control symbols: {kind}")));
        }

        [chars[PREFIX_LEN], chars[PREFIX_LEN + 1], chars[PREFIX_LEN + 2], chars[PREFIX_LEN + 3]]
    } else {
        return Ok(None);
    };

    Ok(Some(UnitDef { model: index, up: symbols[0], down: symbols[1], left: symbols[2], right: symbols[3] }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(kind: &str, x: i32, y: i32, shape: &str, goal: &str) -> ModelJson {
        ModelJson { kind: kind.into(), x, y, shape: shape.into(), goal: goal.into(), is_left: false }
    }

    #[test]
    fn kind_table_units_and_border() {
        let json = LevelJson {
            name: "t".into(),
            width: 8,
            height: 4,
            models: vec![
                model("item_fixed", 0, 0, "XXXXXXXX\n", "goal_no"),
                model("fish_small", 1, 1, "XX\n", "goal_escape"),
                model("fish_big", 3, 1, "XXX\n", "goal_escape"),
                model("item_heavy", 1, 2, "X\n", ""),
                model("item_fixed", 2, 2, "X\n", "goal_out"),
                model("output_left", 3, 2, "X\n", "goal_no"),
                model("fish_extra-wxyz", 4, 2, "X\n", "goal_alive"),
                model("fish_EXTRA-WXYZ", 5, 2, "X\n", "goal_alive"),
            ],
            source_level: None,
        };
        let level = Level::build(&json).unwrap();
        assert_eq!((level.model_count(), level.border_index()), (8, 8));

        let border = &level.models[level.border_index()];
        assert_eq!(
            (border.kind.as_str(), border.x, border.y, border.weight, border.power),
            ("border", -1, -1, Weight::Fixed, Weight::None)
        );
        assert!(border.is_left && !border.is_alive);
        assert_eq!(border.shape.mark_count(), 1);

        let small = &level.models[1];
        assert_eq!(
            (small.weight, small.power, small.is_alive, small.goal),
            (Weight::Light, Weight::Light, true, GoalKind::Escape)
        );
        let big = &level.models[2];
        assert_eq!((big.weight, big.power), (Weight::Light, Weight::Heavy));
        assert_eq!(level.models[3].weight, Weight::Heavy);
        assert_eq!(level.models[3].goal, GoalKind::No);
        let plug = &level.models[5];
        assert_eq!((plug.weight, plug.out_dir, plug.out_capacity), (Weight::Fixed, Dir::Left, 2));
        assert_eq!((level.models[7].power, level.models[7].goal), (Weight::Heavy, GoalKind::Alive));

        let units: Vec<(usize, [char; 4])> = level.units.iter().map(|u| (u.model, u.symbols())).collect();
        assert_eq!(
            units,
            [
                (1, ['u', 'd', 'l', 'r']),
                (2, ['U', 'D', 'L', 'R']),
                (6, ['w', 'x', 'y', 'z']),
                (7, ['W', 'X', 'Y', 'Z'])
            ]
        );

        // The wall (0) is the only immovable model: 4 is FIXED but goal_out, 5 is a plug.
        assert_eq!(&*level.mutable_models, &[1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn errors_match_csharp() {
        let mut json = LevelJson { name: "e".into(), ..Default::default() };
        json.models = vec![model("item_wobbly", 0, 0, "X\n", "")];
        assert_eq!(Level::build(&json).unwrap_err().to_string(), "unknown model kind: item_wobbly");
        json.models = vec![model("output_sideways", 0, 0, "X\n", "")];
        assert_eq!(Level::build(&json).unwrap_err().to_string(), "unknown output dir: output_sideways");
        json.models = vec![model("fish_extra-ab", 0, 0, "X\n", "")];
        assert_eq!(
            Level::build(&json).unwrap_err().to_string(),
            "extra fish kind must specify 4 control symbols: fish_extra-ab"
        );
    }
}
