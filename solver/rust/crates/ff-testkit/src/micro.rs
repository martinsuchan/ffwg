//! Port of the reusable part of the C# suite's `Micro/MicroLevel.cs`
//! (`MicroLevel`, `TrapOutcome`, `MicroCorpus`, `ScenarioCorpus`) and the
//! `XorShift` generator from `Micro/MicroFuzzer.cs`. Later waves extend this
//! (MicroFuzzer, ReferenceBfs, the micro check matrix).

use std::path::Path;
use std::sync::OnceLock;

use ff_physics::{Error, Level, LevelJson, LvlFormat, Result};

/// What a scenario trap's last move causes (C# `TrapOutcome`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrapOutcome {
    /// A fish dies (`Room::is_solvable` turns false).
    Dead,
    /// Everyone is alive, but no sequence of moves solves the level any more.
    Lost,
    /// The engine refuses the move (`Room::apply_move` returns false): nothing happens.
    Blocked,
}

/// A hand-drawn micro-level for the regression suite: a few-dozen-cell room in
/// ASCII ([`LvlFormat`], which owns the map and legend syntax), with a header
/// saying what it is for and what its optimum is.
///
/// ```text
/// # expect: 4                  optimal length, or "none" for unsolvable
/// # tags:   goal_out, facing
/// # why:    free text - any key that is not one of the below is a comment
/// # detour: lllul              a valid but longer solution, for the window optimiser
/// # known-bug: admissible=C3   checks this level is known to fail, with the bug's id
/// # lesson: free text          what a scenario level teaches (solver/scenarios)
/// # trap: rrd -> dead          a tempting line: legal and still solvable before its last
///                              move; that move kills a fish (dead), leaves no solution
///                              (lost), or is refused by the engine (blocked)
/// ```
///
/// The `expect` value is written by hand and checked against the independent
/// oracle (ReferenceBfs) - never against a solver under test. `known-bug`
/// entries name a check (`admissible`, `matrix:astar-stuck`, or a prefix like
/// `matrix`) and the id of the finding that breaks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicroLevel {
    pub name: String,
    /// The optimal length, or `None` when the level has no solution at all.
    pub expect: Option<i32>,
    pub tags: Vec<String>,
    /// check -> finding id, in first-insertion order (a repeated check keeps its
    /// place and takes the later id, like the C# dictionary).
    pub known_bugs: Vec<(String, String)>,
    pub detour: Option<String>,
    /// What a scenario level teaches, one line; `None` outside `solver/scenarios`.
    pub lesson: Option<String>,
    /// Tempting move lines whose last move is the mistake, with what it causes.
    pub traps: Vec<(String, TrapOutcome)>,
    pub json: LevelJson,
}

impl MicroLevel {
    /// Builds the level; panics on bad level data (the files are checked in).
    pub fn build(&self) -> Level {
        Level::build(&self.json).unwrap_or_else(|e| panic!("{}: {e}", self.name))
    }

    /// The finding that breaks `check` on this level, or `None`.
    pub fn known_bug(&self, check: &str) -> Option<&str> {
        self.known_bugs
            .iter()
            .find(|(key, _)| check == key || (check.starts_with(key.as_str()) && check[key.len()..].starts_with(':')))
            .map(|(_, id)| id.as_str())
    }

    /// C# `MicroLevel.Parse`.
    pub fn parse(name: &str, text: &str) -> Result<MicroLevel> {
        let file = LvlFormat::parse(name, text)?;
        let mut tags = Vec::new();
        let mut bugs: Vec<(String, String)> = Vec::new();
        let mut traps = Vec::new();
        let mut expect = None;
        let mut expect_seen = false;

        for (key, value) in &file.headers {
            match key.as_str() {
                "expect" => {
                    expect_seen = true;
                    expect = if value == "none" {
                        None
                    } else {
                        Some(value.trim().parse::<i32>().map_err(|_| {
                            Error::invalid_data(format!("The input string '{value}' was not in a correct format."))
                        })?)
                    };
                }
                "tags" => tags.extend(split_trimmed(value, ',').map(str::to_string)),
                "known-bug" => {
                    for entry in split_trimmed(value, ',') {
                        let parts: Vec<&str> = entry.splitn(2, '=').map(str::trim).collect();
                        if parts.len() != 2 {
                            return Err(LvlFormat::error(
                                name,
                                &format!("known-bug entry must be check=ID: '{entry}'"),
                            ));
                        }

                        match bugs.iter_mut().find(|(k, _)| k == parts[0]) {
                            Some(slot) => slot.1 = parts[1].to_string(),
                            None => bugs.push((parts[0].to_string(), parts[1].to_string())),
                        }
                    }
                }
                "trap" => traps.push(parse_trap(name, value)?),
                _ => {} // detour and lesson are read below; anything else is a comment (why, note, ...)
            }
        }

        if !expect_seen {
            return Err(LvlFormat::error(name, "missing '# expect:' (a number, or 'none')"));
        }

        Ok(MicroLevel {
            name: name.to_string(),
            expect,
            tags,
            known_bugs: bugs,
            detour: file.header("detour").map(str::to_string),
            lesson: file.header("lesson").map(str::to_string),
            traps,
            json: file.json,
        })
    }
}

impl std::fmt::Display for MicroLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// C# `Split(sep, TrimEntries | RemoveEmptyEntries)`.
fn split_trimmed(value: &str, separator: char) -> impl Iterator<Item = &str> {
    value.split(separator).map(str::trim).filter(|s| !s.is_empty())
}

fn parse_trap(name: &str, value: &str) -> Result<(String, TrapOutcome)> {
    let parts: Vec<&str> = value.splitn(2, "->").map(str::trim).collect();
    if parts.len() != 2 {
        return Err(LvlFormat::error(name, &format!("trap must be '<moves> -> dead|lost|blocked': '{value}'")));
    }

    let moves: String = parts[0].chars().filter(|c| !c.is_whitespace()).collect();
    // The outcome may be followed by a comment: "-> dead   (the bar falls on it)".
    let outcome = parts[1].split(' ').next().unwrap_or("");
    if moves.is_empty() {
        return Err(LvlFormat::error(name, &format!("trap has no moves: '{value}'")));
    }

    match outcome {
        "dead" => Ok((moves, TrapOutcome::Dead)),
        "lost" => Ok((moves, TrapOutcome::Lost)),
        "blocked" => Ok((moves, TrapOutcome::Blocked)),
        _ => Err(LvlFormat::error(name, &format!("trap outcome must be dead, lost or blocked: '{value}'"))),
    }
}

/// Every `*.lvl` in `directory`, in (ordinal) name order (C# `MicroCorpus.Load`).
/// Panics on an unreadable or malformed file.
pub fn load_dir(directory: &Path) -> Vec<MicroLevel> {
    crate::lvl_files(directory)
        .into_iter()
        .map(|path| {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            MicroLevel::parse(&name, &text).unwrap_or_else(|e| panic!("{e}"))
        })
        .collect()
}

/// The micro-level set (`Micro/Levels/*.lvl`), loaded once (C# `MicroCorpus.All`).
pub fn micro_levels() -> &'static [MicroLevel] {
    static LEVELS: OnceLock<Vec<MicroLevel>> = OnceLock::new();
    LEVELS.get_or_init(|| load_dir(&crate::micro_levels_dir()))
}

/// Micro level names, in name order.
pub fn micro_level_names() -> Vec<String> {
    micro_levels().iter().map(|l| l.name.clone()).collect()
}

/// C# `MicroCorpus.Get(name)`; panics if there is no such level.
pub fn micro_level(name: &str) -> &'static MicroLevel {
    let mut matches = micro_levels().iter().filter(|l| l.name == name);
    let level = matches.next().unwrap_or_else(|| panic!("no micro level '{name}'"));
    assert!(matches.next().is_none(), "two micro levels named '{name}'");
    level
}

/// The scenario set (`solver/scenarios/*.lvl`), loaded once (C# `ScenarioCorpus.All`).
/// Found from the micro directory (Micro -> test project -> tests -> solver), as
/// C# finds it from its source file - not through [`ff_physics::Corpus`], so
/// `ScenarioTests` can check the two agree.
pub fn scenario_levels() -> &'static [MicroLevel] {
    static LEVELS: OnceLock<Vec<MicroLevel>> = OnceLock::new();
    LEVELS.get_or_init(|| load_dir(&scenarios_dir()))
}

/// C# `ScenarioCorpus.Dir`: `Micro/../../../scenarios`.
pub fn scenarios_dir() -> std::path::PathBuf {
    let micro = crate::micro_dir();
    micro.parent().and_then(Path::parent).and_then(Path::parent).expect("Micro has three ancestors").join("scenarios")
}

/// C# `ScenarioCorpus.Get(name)`.
pub fn scenario_level(name: &str) -> &'static MicroLevel {
    scenario_levels().iter().find(|l| l.name == name).unwrap_or_else(|| panic!("no scenario '{name}'"))
}

/// The suite's deterministic generator (C# `XorShift` in Micro/MicroFuzzer.cs):
/// xorshift64 with a golden-ratio scrambled, odd seed.
#[derive(Clone, Debug)]
pub struct XorShift {
    state: u64,
}

impl XorShift {
    pub fn new(seed: u64) -> XorShift {
        XorShift { state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1 }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }

    /// Uniform in `[min, max)` (C# `Next(min, max)`).
    pub fn next(&mut self, min: i32, max: i32) -> i32 {
        min + (self.next_u64() % ((max - min) as u64)) as i32
    }

    /// C# `Chance(p)`.
    pub fn chance(&mut self, p: f64) -> bool {
        ((self.next_u64() % 1_000_000) as f64) < p * 1_000_000.0
    }
}

/// FNV-1a 64 over a string's UTF-16 code units, as the C# digest test seeds its
/// walks (`seed = (seed ^ c) * prime` per `char`).
pub fn fnv1a_utf16(text: &str) -> u64 {
    let mut seed = 1_469_598_103_934_665_603u64;
    for c in text.encode_utf16() {
        seed = (seed ^ c as u64).wrapping_mul(1_099_511_628_211);
    }

    seed
}
