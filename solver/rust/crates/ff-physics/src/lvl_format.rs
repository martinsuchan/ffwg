//! Port of `LvlFormat.cs`: the hand-drawn `.lvl` level format.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::error::{Error, Result};
use crate::level_data::{LevelJson, ModelJson};

/// A hand-drawn level in ASCII (`*.lvl`): the format of the solver's micro levels
/// (`tests/.../Micro/Levels`) and of the item scenarios (`solver/scenarios`,
/// solver/docs/039), which `ffgame` also plays.
///
/// ```text
/// # expect: 4                  any "# key: value" line is a header (see headers)
/// # why:    free text
/// # s: fish_small > goal_alive  a one-character key is a legend entry: char, kind,
/// # A: item_light goal_out        facing (< or >), goal
/// XXXXXXXXXX
/// X........X
/// X.sssA....
/// XXXXXXXXXX
/// ```
///
/// 'X' is the room's wall (one item_fixed model, index 0), '.' is water, and
/// every legend character is one model whose shape is all the cells drawn with it.
/// Models are numbered wall first, then in legend order. Fish default to goal_escape
/// and everything else to no goal; facing defaults to left. Header lines must come
/// before the map; a '#' line without a colon is a plain comment.
///
/// Quirks kept from C#: a continuation line of a multi-line comment
/// (`#   more text`) that happens to contain a colon is read as a header; a
/// legend key that repeats yields two identical models; legend tokens split on
/// spaces only (not tabs); kinds are not validated here (`Level::build` does).
pub struct LvlFormat;

impl LvlFormat {
    /// Reads a `.lvl` file; the level is named after the file (stem).
    pub fn load_file(path: impl AsRef<Path>) -> Result<LvlFile> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Self::parse(&name, &text)
    }

    /// Parses `.lvl` text. Errors ([`Error::InvalidData`], messages prefixed
    /// `"<name>.lvl: "`) if the text is not a well-formed level.
    pub fn parse(name: &str, text: &str) -> Result<LvlFile> {
        let mut legend: Vec<LegendEntry> = Vec::new();
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut map: Vec<Vec<char>> = Vec::new();
        let mut map_ended = false;

        let normalized = text.replace("\r\n", "\n");
        for raw in normalized.trim_start_matches('\u{feff}').split('\n') {
            let line = raw.trim_end();
            if let Some(rest) = line.strip_prefix('#') {
                if !map.is_empty() {
                    return Err(Self::error(name, "header line after the map"));
                }

                let body = rest.trim();
                let colon = match body.find(':') {
                    Some(c) if c > 0 => c,
                    _ => continue, // plain comment
                };

                let key = body[..colon].trim();
                let value = body[colon + 1..].trim();
                // C# `key.Length == 1` counts UTF-16 units: one BMP character.
                let mut chars = key.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if c.len_utf16() == 1 => legend.push(parse_legend(name, c, value)?),
                    _ => headers.push((key.to_string(), value.to_string())),
                }

                continue;
            }

            if line.is_empty() {
                map_ended |= !map.is_empty();
                continue;
            }

            if map_ended {
                return Err(Self::error(name, "blank line inside the map"));
            }

            map.push(line.chars().collect());
        }

        if map.is_empty() {
            return Err(Self::error(name, "no map"));
        }

        let width = map.iter().map(|l| l.iter().map(|c| c.len_utf16()).sum::<usize>()).max().unwrap_or(0) as i32;
        let height = map.len() as i32;

        let mut cells: HashMap<char, Vec<(i32, i32)>> = HashMap::new();
        for (y, row) in map.iter().enumerate() {
            for (x, &c) in row.iter().enumerate() {
                if c == '.' {
                    continue;
                }

                if c != 'X' && !legend.iter().any(|l| l.key == c) {
                    return Err(Self::error(name, &format!("map character '{c}' at ({x},{y}) is not in the legend")));
                }

                cells.entry(c).or_default().push((x as i32, y as i32));
            }
        }

        let mut models = Vec::with_capacity(legend.len() + 1);
        if let Some(walls) = cells.get(&'X') {
            models.push(model("item_fixed", walls, true, "goal_no"));
        }

        for entry in &legend {
            let Some(model_cells) = cells.get(&entry.key) else {
                return Err(Self::error(name, &format!("legend character '{}' does not appear in the map", entry.key)));
            };

            models.push(model(&entry.kind, model_cells, entry.is_left, &entry.goal));
        }

        let json = LevelJson { name: name.to_string(), width, height, models, source_level: None };
        Ok(LvlFile { name: name.to_string(), json, headers })
    }

    /// The error every format problem raises, prefixed with the file's name
    /// (`"<name>.lvl: <message>"`).
    pub fn error(name: &str, message: &str) -> Error {
        Error::InvalidData(format!("{name}.lvl: {message}"))
    }
}

struct LegendEntry {
    key: char,
    kind: String,
    is_left: bool,
    goal: String,
}

fn parse_legend(name: &str, key: char, value: &str) -> Result<LegendEntry> {
    if key == 'X' || key == '.' {
        return Err(LvlFormat::error(name, &format!("'{key}' is reserved and cannot be a legend key")));
    }

    let mut tokens = value.split(' ').filter(|t| !t.is_empty());
    let Some(kind) = tokens.next() else {
        return Err(LvlFormat::error(name, &format!("legend '{key}' has no kind")));
    };

    let is_fish = kind.starts_with("fish_");
    let mut is_left = true;
    let mut goal = if is_fish { "goal_escape" } else { "goal_no" };

    for token in tokens {
        match token {
            "<" => is_left = true,
            ">" => is_left = false,
            "goal_escape" | "goal_out" | "goal_alive" | "goal_no" => goal = token,
            _ => return Err(LvlFormat::error(name, &format!("legend '{key}': unknown token '{token}'"))),
        }
    }

    Ok(LegendEntry { key, kind: kind.to_string(), is_left, goal: goal.to_string() })
}

fn model(kind: &str, cells: &[(i32, i32)], is_left: bool, goal: &str) -> ModelJson {
    let min_x = cells.iter().map(|c| c.0).min().unwrap_or(0);
    let min_y = cells.iter().map(|c| c.1).min().unwrap_or(0);
    let max_x = cells.iter().map(|c| c.0).max().unwrap_or(-1);
    let max_y = cells.iter().map(|c| c.1).max().unwrap_or(-1);
    let occupied: HashSet<(i32, i32)> = cells.iter().copied().collect();

    let mut shape = String::new();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            shape.push(if occupied.contains(&(x, y)) { 'X' } else { '.' });
        }

        shape.push('\n');
    }

    ModelJson { kind: kind.to_string(), x: min_x, y: min_y, shape, goal: goal.to_string(), is_left }
}

/// A parsed `.lvl`: the level, plus its header lines in file order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LvlFile {
    pub name: String,

    pub json: LevelJson,

    /// Every "# key: value" header that is not a legend entry, in file order
    /// (keys may repeat).
    pub headers: Vec<(String, String)>,
}

impl LvlFile {
    /// The first value of `key`, or `None`.
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Every value of `key`, in file order.
    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.headers.iter().filter(move |(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// The `expect` header as a move count: the proven optimum; `None` if absent
    /// or not an integer ("none").
    pub fn expect(&self) -> Option<i32> {
        self.header("expect").and_then(|v| v.trim().parse().ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\u{feff}# expect: 4\r\n# why:    free text: with colon\r\n# just a comment\r\n\
        # s: fish_small > goal_alive\r\n# A: item_light goal_out\r\n# tags: a\r\n# tags: b\r\n\
        XXXXXXXXXX\r\nX........X  \r\nX.sssA....\r\nXXXXXXXXXX\r\n\r\n";

    #[test]
    fn parses_sample() {
        let lvl = LvlFormat::parse("sample", SAMPLE).unwrap();
        assert_eq!(lvl.expect(), Some(4));
        assert_eq!(lvl.header("why"), Some("free text: with colon"));
        assert_eq!(lvl.all("tags").collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(lvl.headers.len(), 4);

        let json = &lvl.json;
        assert_eq!((json.name.as_str(), json.width, json.height), ("sample", 10, 4));
        assert_eq!(json.models.len(), 3);
        let wall = &json.models[0];
        assert_eq!(
            (wall.kind.as_str(), wall.x, wall.y, wall.goal.as_str(), wall.is_left),
            ("item_fixed", 0, 0, "goal_no", true)
        );
        assert_eq!(wall.shape, "XXXXXXXXXX\nX........X\nX.........\nXXXXXXXXXX\n");
        let fish = &json.models[1];
        assert_eq!((fish.kind.as_str(), fish.x, fish.y, fish.shape.as_str()), ("fish_small", 2, 2, "XXX\n"));
        assert_eq!((fish.goal.as_str(), fish.is_left), ("goal_alive", false));
        let item = &json.models[2];
        assert_eq!((item.x, item.y, item.goal.as_str(), item.is_left), (5, 2, "goal_out", true));
    }

    #[test]
    fn defaults_and_expect_none() {
        let lvl = LvlFormat::parse("d", "# expect: none\n# b: fish_big\n# H: item_heavy\nXbX\nXHX\n").unwrap();
        assert_eq!(lvl.expect(), None);
        assert_eq!(lvl.json.models[1].goal, "goal_escape");
        assert_eq!(lvl.json.models[2].goal, "goal_no");
        assert!(lvl.json.models[1].is_left);
    }

    #[test]
    fn errors() {
        let err = |text: &str| LvlFormat::parse("e", text).unwrap_err().to_string();
        assert_eq!(err("# a: x\n"), "e.lvl: no map");
        assert_eq!(err("X\n# a: b\n"), "e.lvl: header line after the map");
        assert_eq!(err("X\n\nX\n"), "e.lvl: blank line inside the map");
        assert_eq!(err("XqX\n"), "e.lvl: map character 'q' at (1,0) is not in the legend");
        assert_eq!(err("# q: item_light\nX\n"), "e.lvl: legend character 'q' does not appear in the map");
        assert_eq!(err("# X: item_light\nX\n"), "e.lvl: 'X' is reserved and cannot be a legend key");
        assert_eq!(err("# q:\nXqX\n"), "e.lvl: legend 'q' has no kind");
        assert_eq!(err("# q: item_light ^\nXqX\n"), "e.lvl: legend 'q': unknown token '^'");
    }
}
