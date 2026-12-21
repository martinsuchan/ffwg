//! Port of `Corpus.cs`: finding and reading the level corpus on disk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::error::{Error, Result};
use crate::level::Level;
use crate::level_data::LevelLoader;

/// A level's place on the world map: its branch, and its play order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LevelPlace {
    /// The game's own section name, in English ("Ship Wrecks"); empty if
    /// worlddesc.lua does not name one.
    pub branch: String,
    /// Position in worldmap.lua's declaration order.
    pub order: i32,
}

/// Locates and reads the level corpus: the exported levels in `solver/levels`
/// and the recorded solutions in `legacy/solution`.
///
/// File-system concerns rather than physics, but they live in this crate
/// because both the CLI and the tests need them, and [`LevelLoader`] already
/// reads levels off disk here. Lazily loaded tables (`level_names`,
/// `hall_of_fame`, `world_map`) are cached on first use; the type is `Sync`, so
/// one instance can be shared by every test thread (see ff-testkit).
#[derive(Debug)]
pub struct Corpus {
    levels_dir: PathBuf,
    solutions_dir: PathBuf,
    docs_dir: PathBuf,
    scenarios_dir: PathBuf,
    script_dir: PathBuf,
    level_names: OnceLock<Vec<String>>,
    hall_of_fame: OnceLock<HashMap<String, (i32, String)>>,
    hall_of_fame_numbers: OnceLock<HashMap<String, i32>>,
    world_map: OnceLock<HashMap<String, LevelPlace>>,
}

impl Corpus {
    /// The subfolder of [`Corpus::solutions_dir`] holding the archive's
    /// solutions that a shorter one replaced.
    pub const ORIGINAL_SOLUTIONS_FOLDER: &'static str = "old";

    fn new(levels_dir: PathBuf, solutions_dir: PathBuf, docs_dir: PathBuf) -> Corpus {
        let scenarios_dir = parent_or_dot(&levels_dir).join("scenarios");
        let script_dir = parent_or_dot(&solutions_dir).join("script");
        Corpus {
            levels_dir,
            solutions_dir,
            docs_dir,
            scenarios_dir,
            script_dir,
            level_names: OnceLock::new(),
            hall_of_fame: OnceLock::new(),
            hall_of_fame_numbers: OnceLock::new(),
            world_map: OnceLock::new(),
        }
    }

    /// Finds the corpus by walking up from the running executable's directory
    /// (and then the working directory) for an ancestor holding both
    /// `solver/levels` and `legacy/solution` - the CLI and the tests both run
    /// from wherever the build put them, not from the repo root. Either
    /// directory can be overridden (`--levels`, `--solutions`).
    ///
    /// Errors with [`Error::DirectoryNotFound`] if neither an override nor a
    /// repository root resolves.
    pub fn resolve(levels_dir: Option<&Path>, solutions_dir: Option<&Path>) -> Result<Corpus> {
        Self::resolve_from(levels_dir, solutions_dir, &default_search_starts())
    }

    /// [`Corpus::resolve`] with explicit start directories for the upward walk
    /// (tried in order). The tests add `CARGO_MANIFEST_DIR` as a last resort.
    pub fn resolve_from(levels_dir: Option<&Path>, solutions_dir: Option<&Path>, starts: &[PathBuf]) -> Result<Corpus> {
        let root = if levels_dir.is_none() || solutions_dir.is_none() { find_repo_root(starts) } else { None };

        let levels_dir =
            levels_dir.map(Path::to_path_buf).or_else(|| root.as_ref().map(|r| r.join("solver").join("levels")));
        let solutions_dir =
            solutions_dir.map(Path::to_path_buf).or_else(|| root.as_ref().map(|r| r.join("legacy").join("solution")));

        match (levels_dir, solutions_dir) {
            (Some(levels), Some(solutions)) => {
                let docs = parent_or_dot(&levels).join("docs");
                Ok(Corpus::new(levels, solutions, docs))
            }
            _ => Err(Error::DirectoryNotFound(
                "could not locate the repository root (looked for a directory holding both \
                 solver/levels and legacy/solution). Run scripts\\export-levels.ps1, or pass \
                 the directories explicitly."
                    .to_string(),
            )),
        }
    }

    /// The repository root as found by the upward walk from `starts`, if any.
    pub fn find_repo_root(starts: &[PathBuf]) -> Option<PathBuf> {
        find_repo_root(starts)
    }

    /// Where the solver's own reference data lives (the hall of fame, results):
    /// `solver/docs`, beside the levels directory.
    pub fn docs_dir(&self) -> &Path {
        &self.docs_dir
    }

    pub fn levels_dir(&self) -> &Path {
        &self.levels_dir
    }

    /// The hand-written item scenarios (`solver/scenarios/*.lvl`, [`crate::LvlFormat`],
    /// solver/docs/039), beside the levels directory.
    pub fn scenarios_dir(&self) -> &Path {
        &self.scenarios_dir
    }

    pub fn solutions_dir(&self) -> &Path {
        &self.solutions_dir
    }

    /// The game's own Lua tree (legacy/script), read only for level metadata.
    pub fn script_dir(&self) -> &Path {
        &self.script_dir
    }

    /// Scenario names (file names without .lvl), sorted ordinally; empty if the
    /// directory is missing. Re-read on every call, like the C# property.
    pub fn scenario_names(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.scenarios_dir) else {
            return Vec::new();
        };

        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lvl")))
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        names.sort_by(|a, b| ordinal_cmp(a, b));
        names
    }

    pub fn has_scenario(&self, name: &str) -> bool {
        self.scenario_path(name).is_file()
    }

    pub fn scenario_path(&self, name: &str) -> PathBuf {
        self.scenarios_dir.join(format!("{name}.lvl"))
    }

    /// Level codenames from the export's index.json, in export order. Cached
    /// after the first successful read.
    pub fn level_names(&self) -> Result<&[String]> {
        if let Some(names) = self.level_names.get() {
            return Ok(names);
        }

        let names = LevelLoader::load_index(&self.levels_dir)?;
        Ok(self.level_names.get_or_init(|| names))
    }

    pub fn has_level(&self, name: &str) -> bool {
        self.level_path(name).is_file()
    }

    pub fn level_path(&self, name: &str) -> PathBuf {
        self.levels_dir.join(format!("{name}.json"))
    }

    pub fn load_level(&self, name: &str) -> Result<Level> {
        Level::build(&LevelLoader::load_file(self.level_path(name))?)
    }

    /// Reads a reference solution out of `legacy/solution/<name>.lua`.
    /// The whole file is one assignment:
    /// `saved_moves = 'uuuuuulllDDDRRR...'`
    /// which is the same flat symbol string the browser port records and replays
    /// (docs/021), so no Lua interpreter is involved.
    ///
    /// This is the best solution known, which the web sandbox replays. Where the
    /// solver found a shorter one, it replaced the archive's, and the archive's
    /// moved to `legacy/solution/old/`: see [`Corpus::try_read_original_solution`].
    pub fn try_read_solution(&self, name: &str) -> Option<String> {
        try_read_moves(&self.solutions_dir.join(format!("{name}.lua")))
    }

    /// The archive's solution: `legacy/solution/old/<name>.lua` where a shorter
    /// one has replaced it, else the same file as [`Corpus::try_read_solution`].
    /// The tests pinned to the original move strings read this one. The results'
    /// "bundled" column does not: it shows what legacy/solution holds now.
    pub fn try_read_original_solution(&self, name: &str) -> Option<String> {
        let old = self.solutions_dir.join(Self::ORIGINAL_SOLUTIONS_FOLDER).join(format!("{name}.lua"));
        if old.is_file() { try_read_moves(&old) } else { self.try_read_solution(name) }
    }

    /// The hall of fame: the best move count known for each level, and who set
    /// it. Parsed from solver/docs/worldfame.lua, which is the game's own format:
    /// `node_bestSolution("start", 54, "Pavel Danihelka")`
    /// These are the numbers the solver is measured against. Empty if the file
    /// is missing; a later line for the same level wins.
    pub fn hall_of_fame(&self) -> &HashMap<String, (i32, String)> {
        self.hall_of_fame.get_or_init(|| {
            let mut best = HashMap::new();
            for args in lua_calls(&self.docs_dir.join("worldfame.lua"), "node_bestSolution") {
                if args.len() >= 3
                    && let Some(steps) = parse_int(&args[1])
                {
                    best.insert(args[0].clone(), (steps, args[2].clone()));
                }
            }

            best
        })
    }

    /// The level numbers of the hall of fame (fillets.sourceforge.net/halloffame.php),
    /// 1 to 81: the position of a level's first line in solver/docs/worldfame.lua,
    /// which lists the levels in that order. The reference order of the levels.
    pub fn hall_of_fame_numbers(&self) -> &HashMap<String, i32> {
        self.hall_of_fame_numbers.get_or_init(|| {
            let mut numbers = HashMap::new();
            for args in lua_calls(&self.docs_dir.join("worldfame.lua"), "node_bestSolution") {
                if let Some(name) = args.first() {
                    let next = numbers.len() as i32 + 1;
                    numbers.entry(name.clone()).or_insert(next);
                }
            }

            numbers
        })
    }

    /// Where a level sits on the world map: which branch (the game's own section
    /// name) and how far along the map it is. Purely descriptive - the solver
    /// never navigates the map - but it is what turns the results table from an
    /// alphabetical list into the order the game is actually played in.
    pub fn world_map(&self) -> &HashMap<String, LevelPlace> {
        self.world_map.get_or_init(|| {
            // Branch names come from worlddesc.lua's 4th argument (the section a
            // level belongs to), read in English so the table does not change
            // meaning with the port's language setting:
            //   worldmap_addDesc("start", "en", "How It All Started", "Fish House")
            let mut branches: HashMap<String, String> = HashMap::new();
            for args in lua_calls(&self.script_dir.join("worlddesc.lua"), "worldmap_addDesc") {
                if args.len() >= 4 && args[1] == "en" {
                    branches.insert(args[0].clone(), args[3].clone());
                }
            }

            // Play order is the order the nodes are declared in worldmap.lua:
            //   branch_addNode(parent, codename, datafile, x, y, hidden, poster)
            let mut places = HashMap::new();
            let mut order = 0;
            for args in lua_calls(&self.script_dir.join("worldmap.lua"), "branch_addNode") {
                if args.len() >= 2 {
                    let branch = branches.get(&args[1]).cloned().unwrap_or_default();
                    places.insert(args[1].clone(), LevelPlace { branch, order });
                    order += 1;
                }
            }

            places
        })
    }

    /// Levels that have both exported geometry and a recorded solution, in
    /// index order.
    pub fn levels_with_solutions(&self) -> Result<Vec<String>> {
        Ok(self
            .level_names()?
            .iter()
            .filter(|name| self.has_level(name) && self.try_read_solution(name).is_some())
            .cloned()
            .collect())
    }
}

/// C# `Path.GetDirectoryName(p) ?? "."`.
fn parent_or_dot(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

/// C# `AppContext.BaseDirectory` then `Directory.GetCurrentDirectory()`.
fn default_search_starts() -> Vec<PathBuf> {
    let mut starts = Vec::with_capacity(2);
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        starts.push(dir);
    }

    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }

    starts
}

fn find_repo_root(starts: &[PathBuf]) -> Option<PathBuf> {
    for start in starts {
        let start = if start.is_absolute() {
            start.clone()
        } else {
            std::env::current_dir().map(|cwd| cwd.join(start)).unwrap_or_else(|_| start.clone())
        };

        let mut dir = Some(start.as_path());
        while let Some(d) = dir {
            if d.join("solver").join("levels").is_dir() && d.join("legacy").join("solution").is_dir() {
                return Some(d.to_path_buf());
            }

            dir = d.parent();
        }
    }

    None
}

/// C# `File.ReadAllText`: UTF-8 with the BOM dropped, invalid bytes replaced.
fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

fn try_read_moves(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }

    parse_saved_moves(&read_text(path)?)
}

/// The move string of a solution file's text, `saved_moves = '...'` (the one
/// format every solution file uses, docs/021); `None` without the assignment
/// or its closing quote. Shared by [`Corpus::try_read_solution`] and the CLI's
/// solution-file options.
pub fn parse_saved_moves(text: &str) -> Option<String> {
    let assignment = text.find("saved_moves")?;
    let open = assignment + text[assignment..].find('\'')?;
    let close = open + 1 + text[open + 1..].find('\'')?;
    Some(text[open + 1..close].to_string())
}

/// C# `int.TryParse` (NumberStyles.Integer, invariant): optional surrounding
/// whitespace and a leading sign.
fn parse_int(text: &str) -> Option<i32> {
    text.trim().parse().ok()
}

/// String.CompareOrdinal: UTF-16 code-unit order (equal to byte order for the
/// ASCII names this sees).
fn ordinal_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Yields the arguments of every `call` in a Lua file, with quotes stripped.
///
/// Not a Lua parser: these files are flat lists of one call per line with
/// literal arguments, and reading them this way keeps the solver free of a
/// Lua runtime (the browser port needs one; this does not). Commas inside
/// string literals are respected, since a level name may well contain one.
/// A missing file yields nothing.
pub(crate) fn lua_calls(path: &Path, call: &str) -> Vec<Vec<String>> {
    let Some(text) = read_text(path) else {
        return Vec::new();
    };

    let needle = format!("{call}(");
    let mut calls = Vec::new();
    // File.ReadLines splits on \n, \r\n and a lone \r.
    for line in text.split('\n').flat_map(|l| l.strip_suffix('\r').unwrap_or(l).split('\r')) {
        // Both files open with a commented-out signature line
        // ("-- branch_addNode(parent, codename, ...)"), which otherwise reads
        // as a real call declaring a level named "codename".
        let Some(open) = line.find(&needle) else {
            continue;
        };

        if line.trim_start().starts_with("--") {
            continue;
        }

        let mut args = Vec::with_capacity(4);
        let mut current = String::new();
        let mut quoted = false;
        for c in line[open + needle.len()..].chars() {
            if c == '"' {
                quoted = !quoted;
            } else if !quoted && (c == ',' || c == ')') {
                args.push(current.trim().to_string());
                current.clear();
                if c == ')' {
                    break;
                }
            } else {
                current.push(c);
            }
        }

        // A call continued on the next line (worldmap.lua wraps the long ones)
        // still yields every argument up to the break, which is all any caller
        // here reads.
        if !current.is_empty() {
            args.push(current.trim().to_string());
        }

        calls.push(args);
    }

    calls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lua_call_scanner() {
        let dir = std::env::temp_dir().join(format!("ff-physics-lua-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.lua");
        std::fs::write(&path, "\u{feff}-- f(a, b)\r\nf(\"x, y\", 2, \"z\")\r\n  f( 1 ,\n\tg(3)\rf(\"only\",\n")
            .unwrap();
        let calls = lua_calls(&path, "f");
        assert_eq!(calls, vec![vec!["x, y", "2", "z"], vec!["1"], vec!["only"]]);
        assert!(lua_calls(&dir.join("missing.lua"), "f").is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn saved_moves_extraction() {
        let dir = std::env::temp_dir().join(format!("ff-physics-moves-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("ok.lua");
        std::fs::write(&ok, "\u{feff}saved_moves = 'uuDDlr'\n").unwrap();
        assert_eq!(try_read_moves(&ok).as_deref(), Some("uuDDlr"));
        let bad = dir.join("bad.lua");
        std::fs::write(&bad, "saved_moves = 'unterminated\n").unwrap();
        assert_eq!(try_read_moves(&bad), None);
        assert_eq!(try_read_moves(&dir.join("missing.lua")), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
