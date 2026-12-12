//! Port of `LevelData.cs`: the JSON schema of `solver/levels/<name>.json`
//! ([`LevelJson`], [`ModelJson`]) and [`LevelLoader`].
//!
//! Matches the C# System.Text.Json contract: camelCase names, case-sensitive,
//! unknown fields ignored, missing fields default (`""`, `0`, `false`, empty).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// One level's physics geometry, as produced by web/tools/export-levels.mjs
/// (run via scripts\export-levels.ps1) into solver/levels/<name>.json.
///
/// This is the whole input to the solver: no pictures, no animation frames, no
/// dialogs, no waves. Everything here comes out of the real, unmodified legacy
/// Lua (models.lua + code.lua) via the browser port's loader, so goal
/// reassignment on the nine world-final levels (docs/008) is already applied.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LevelJson {
    pub name: String,

    pub width: i32,

    pub height: i32,

    /// In declaration order; this order is the model index everywhere.
    pub models: Vec<ModelJson>,

    /// The level this one was derived from, if it was hand-simplified in the
    /// editor. Absent for exported levels.
    ///
    /// This matters for more than provenance. Simplifying a level - freezing an
    /// item into the wall, deleting it, moving it - **changes the physics**, so
    /// a solution found on the simplified room is not automatically legal in the
    /// real one. A frozen item cannot fall, for instance, so a solution that
    /// relies on it staying put may fall apart when it is a light item again.
    /// Recording the origin lets the solver re-check its answer against the real
    /// level automatically rather than relying on the user to remember.
    pub source_level: Option<String>,
}

/// One model as declared by the level's addModel() call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelJson {
    /// "fish_small" | "fish_big" | "item_light" | "item_heavy" | "item_fixed" | "output_*" | "fish_extra-wxyz".
    pub kind: String,

    pub x: i32,

    pub y: i32,

    /// ASCII-art occupancy ("X" occupied, "." empty, "\n" next row) - see [`crate::Shape`].
    pub shape: String,

    /// "goal_no" | "goal_out" | "goal_escape" | "goal_alive".
    pub goal: String,

    /// Facing, from the level's addFishAnim(LOOK_LEFT/LOOK_RIGHT) - see docs/023.
    pub is_left: bool,
}

/// Reads level and index JSON files (C# static class `LevelLoader`).
pub struct LevelLoader;

impl LevelLoader {
    /// Reads one level file. A file holding `null` is an error
    /// (`"empty level file: <path>"`), like in C#.
    pub fn load_file(path: impl AsRef<Path>) -> Result<LevelJson> {
        let path = path.as_ref();
        let parsed: Option<LevelJson> = read_json(path)?;
        parsed.ok_or_else(|| Error::invalid_data(format!("empty level file: {}", path.display())))
    }

    /// Level codenames listed in the export's index.json, in export order.
    pub fn load_index(levels_dir: impl AsRef<Path>) -> Result<Vec<String>> {
        let path = levels_dir.as_ref().join("index.json");
        let parsed: Option<Vec<String>> = read_json(&path)?;
        parsed.ok_or_else(|| Error::invalid_data(format!("empty index: {}", path.display())))
    }

    /// Parses level JSON from a string (no file involved).
    pub fn parse(text: &str) -> serde_json::Result<LevelJson> {
        serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text))
    }

    /// Level JSON as the export writes it (camelCase, one-space indent), for
    /// levels the solver derives (`solve --corridor-json`).
    pub fn to_json(level: &LevelJson) -> String {
        let mut bytes = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
        let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
        level.serialize(&mut serializer).expect("a LevelJson always serializes");
        String::from_utf8(bytes).expect("serde_json writes UTF-8")
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    // System.Text.Json skips a UTF-8 BOM; serde_json does not.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text).map_err(|source| Error::Json { path: path.to_path_buf(), source })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camel_case_defaults_and_unknown_fields() {
        let json = r#"{"name":"t","width":3,"height":2,"extra":[1,2],
            "models":[{"kind":"fish_small","x":1,"y":0,"shape":"X\n","goal":"goal_escape","isLeft":true,"zzz":0},
                      {"kind":"item_light"}],
            "sourceLevel":"orig"}"#;
        let level = LevelLoader::parse(json).unwrap();
        assert_eq!((level.name.as_str(), level.width, level.height), ("t", 3, 2));
        assert_eq!(level.source_level.as_deref(), Some("orig"));
        assert_eq!(level.models.len(), 2);
        assert!(level.models[0].is_left);
        assert_eq!(level.models[1], ModelJson { kind: "item_light".into(), ..Default::default() });

        let bare = LevelLoader::parse(r#"{"name":"b"}"#).unwrap();
        assert_eq!(bare.source_level, None);
        assert!(bare.models.is_empty());
    }

    #[test]
    fn names_are_case_sensitive() {
        // System.Text.Json's default is case-sensitive: "IsLeft" is an unknown field.
        let level = LevelLoader::parse(r#"{"models":[{"IsLeft":true}]}"#).unwrap();
        assert!(!level.models[0].is_left);
    }
}
