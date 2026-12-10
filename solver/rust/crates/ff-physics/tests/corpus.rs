//! Wave 1a checks of the data model against the real corpus: every exported
//! level builds, every `.lvl` parses, every recorded solution reads, and level
//! summaries match what the C# `ffsolve info` prints.

use std::collections::HashSet;
use std::fmt::Write as _;

use ff_physics::{Corpus, GoalKind, Level, LevelLoader, LvlFormat, Weight};
use ff_testkit::{Completion, Trial, case, ignorable, inconclusive, lvl_files, run};

fn main() {
    let corpus = ff_testkit::corpus();
    let mut trials: Vec<Trial> = Vec::new();

    // Every level file: the index (82) plus the hand-made cut-outs
    // (windoze-bonus, hanoi-simple).
    for name in all_level_files(corpus) {
        trials.push(case(format!("Levels::build::{name}"), move || {
            let corpus = ff_testkit::corpus();
            let json = LevelLoader::load_file(corpus.level_path(&name)).unwrap();
            let level = Level::build(&json).unwrap();
            assert_eq!(level.name, name, "the JSON name matches the file name");
            assert_eq!(level.model_count(), json.models.len());
            assert!(!level.units.is_empty(), "{name}: no fish");
            assert!(level.mutable_models.iter().all(|&m| m < level.model_count()));
            let border = &level.models[level.border_index()];
            assert_eq!((border.kind.as_str(), border.x, border.y), ("border", -1, -1));
            for (i, def) in level.models.iter().enumerate() {
                assert_eq!(def.shape.mark_x.len(), def.shape.mark_y.len());
                assert!(def.shape.mark_count() > 0 || i == 0, "{name}[{i}] has an empty shape");
            }
        }));
    }

    trials.push(case("Levels::index_has_82_levels", || {
        let names = ff_testkit::corpus().level_names().unwrap();
        assert_eq!(names.len(), 82);
        assert_eq!(names[0], "start");
        assert!(!names.iter().any(|n| n == "windoze-bonus" || n == "hanoi-simple"));
    }));

    trials.push(case("Levels::source_level", || {
        let corpus = ff_testkit::corpus();
        let simple = LevelLoader::load_file(corpus.level_path("hanoi-simple")).unwrap();
        assert_eq!(simple.source_level.as_deref(), Some("hanoi"));
        let exported = LevelLoader::load_file(corpus.level_path("hanoi")).unwrap();
        assert_eq!(exported.source_level, None);
    }));

    // Spot checks against `ffsolve info <level>` (C#, 2026-12-10).
    for (name, expected) in INFO_CS {
        trials.push(case(format!("Levels::info_matches_csharp::{name}"), move || {
            let level = ff_testkit::corpus().load_level(name).unwrap();
            assert_eq!(info(&level), expected.replace("\r\n", "\n"));
        }));
    }

    // The full comparison: FF_INFO_CS names a file of `ffsolve info` output for
    // every level, minus the "settled" lines (which need the Room).
    trials.push(ignorable("Levels::info_matches_csharp_dump", || {
        let Ok(path) = std::env::var("FF_INFO_CS") else {
            return inconclusive("set FF_INFO_CS to a dump of `ffsolve info` for every level to compare");
        };

        // One block per level, each starting with its "level" line, in any order.
        let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        let mut expected: Vec<String> = text.split("level      ").skip(1).map(|b| format!("level      {b}")).collect();
        expected.sort();
        let corpus = ff_testkit::corpus();
        let mut actual: Vec<String> =
            all_level_files(corpus).iter().map(|n| info(&corpus.load_level(n).unwrap())).collect();
        actual.sort();
        assert_eq!(actual.len(), expected.len(), "level count");
        for (a, e) in actual.iter().zip(&expected) {
            assert_eq!(a, e);
        }

        Ok(Completion::Completed)
    }));

    // Every .lvl: the scenarios and the micro levels.
    let lvl_dirs =
        [("Scenarios", corpus.scenarios_dir().to_path_buf()), ("MicroLevels", ff_testkit::micro_levels_dir())];
    for (group, dir) in lvl_dirs {
        let files = lvl_files(&dir);
        assert!(!files.is_empty(), "no .lvl files in {}", dir.display());
        for path in files {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            trials.push(case(format!("LvlFormat::{group}::{name}"), move || {
                let lvl = LvlFormat::load_file(&path).unwrap();
                assert_eq!(lvl.name, name);
                let level = Level::build(&lvl.json).unwrap();
                assert_eq!(lvl.json.models[0].kind, "item_fixed", "the wall comes first");
                assert!(!level.units.is_empty());
                let expect = lvl.header("expect").expect("every .lvl has an expect header");
                assert_eq!(lvl.expect().is_some(), expect != "none", "expect: {expect}");
            }));
        }
    }

    trials.push(case("LvlFormat::scenario_names", || {
        let names = ff_testkit::corpus().scenario_names();
        assert_eq!(names.len(), 12);
        assert_eq!(names[0], "drop-onto-step");
        assert!(names.windows(2).all(|w| w[0] < w[1]));
        assert!(ff_testkit::corpus().has_scenario("push-heavy-row"));
    }));

    trials.push(case("LvlFormat::push_heavy_row_spot_check", || {
        let corpus = ff_testkit::corpus();
        let lvl = LvlFormat::load_file(corpus.scenario_path("push-heavy-row")).unwrap();
        assert_eq!(lvl.expect(), Some(20));
        assert_eq!(lvl.header("tags"), Some("push, heavy, chain, order, two-fish"));
        assert_eq!(lvl.all("trap").count(), 1);
        let json = &lvl.json;
        assert_eq!((json.width, json.height, json.models.len()), (15, 10, 5));
        let kinds: Vec<&str> = json.models.iter().map(|m| m.kind.as_str()).collect();
        assert_eq!(kinds, ["item_fixed", "fish_small", "fish_big", "item_light", "item_heavy"]);
        let fish = &json.models[1];
        assert_eq!(
            (fish.x, fish.y, fish.shape.as_str(), fish.is_left, fish.goal.as_str()),
            (7, 3, "XXX\n", false, "goal_escape")
        );
        let big = &json.models[2];
        assert_eq!((big.x, big.y, big.shape.as_str()), (2, 3, "XXXX\nXXXX\n"));
        let level = Level::build(json).unwrap();
        assert_eq!(level.models[4].weight, Weight::Heavy);
        assert_eq!(&*level.mutable_models, &[1, 2, 3, 4]);
    }));

    // Every recorded solution: legacy/solution/*.lua (81) and old/ (13).
    let solutions = lua_names(corpus.solutions_dir());
    trials.push(case("Solutions::count", move || {
        assert_eq!(solutions.len(), 81);
        let old = lua_names(&ff_testkit::corpus().solutions_dir().join(Corpus::ORIGINAL_SOLUTIONS_FOLDER));
        assert_eq!(old.len(), 13);
        assert_eq!(ff_testkit::corpus().levels_with_solutions().unwrap().len(), 81);
    }));

    for name in lua_names(corpus.solutions_dir()) {
        trials.push(case(format!("Solutions::read::{name}"), move || {
            let corpus = ff_testkit::corpus();
            let moves = corpus.try_read_solution(&name).expect("saved_moves");
            assert!(!moves.is_empty());
            let original = corpus.try_read_original_solution(&name).unwrap();
            let has_old = corpus.solutions_dir().join("old").join(format!("{name}.lua")).is_file();
            assert_eq!(original == moves, !has_old, "old/ holds a different (longer) solution");
            if has_old {
                assert!(original.len() > moves.len(), "the replaced solution is longer");
            }

            // Every symbol drives one of the level's fish.
            let level = corpus.load_level(&name).unwrap();
            let symbols: HashSet<char> = level.units.iter().flat_map(|u| u.symbols()).collect();
            for text in [&moves, &original] {
                if let Some(bad) = text.chars().find(|c| !symbols.contains(c)) {
                    panic!("{name}: symbol '{bad}' is not one of {symbols:?}");
                }
            }
        }));
    }

    trials.push(case("Solutions::start_spot_check", || {
        let moves = ff_testkit::corpus().try_read_solution("start").unwrap();
        assert_eq!(moves, "ULLLLLLLuuuurrrrrrrrrrrrrdddrrrdllrrrrRRRRURRRRRRRRDRR");
        assert_eq!(ff_testkit::corpus().try_read_solution("no-such-level"), None);
    }));

    trials.push(case("Metadata::hall_of_fame", || {
        let fame = ff_testkit::corpus().hall_of_fame();
        assert_eq!(fame.get("start"), Some(&(54, "Pavel Danihelka".to_string())));
        assert!(fame.len() >= 80, "{} entries", fame.len());
    }));

    trials.push(case("Metadata::world_map", || {
        let map = ff_testkit::corpus().world_map();
        // 81 branch_addNode calls; "ending" is branch_setEnding, so not a node.
        assert_eq!(map.len(), 81, "every branch_addNode is a level, the commented signature is not");
        assert!(!map.contains_key("codename"));
        let start = &map["start"];
        assert_eq!((start.branch.as_str(), start.order), ("Fish House", 0));
        assert_eq!(map["briefcase"].order, 1);
        let names = ff_testkit::corpus().level_names().unwrap();
        let missing: Vec<&String> = names.iter().filter(|n| !map.contains_key(n.as_str())).collect();
        assert_eq!(missing, ["ending"], "every indexed level but the ending is on the map");
    }));

    run(trials);
}

/// Level file names (without .json), sorted, minus index.json and images.json.
fn all_level_files(corpus: &Corpus) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(corpus.levels_dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .filter(|n| n != "index" && n != "images")
        .collect();
    names.sort();
    names
}

fn lua_names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "lua"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The first five lines of C# `ffsolve info` (Program.cs `Info`), all of them
/// derived from the Level alone.
fn info(level: &Level) -> String {
    let (mut light, mut heavy, mut fixed, mut fish) = (0, 0, 0, 0);
    for def in &level.models[..level.model_count()] {
        match def.weight {
            Weight::Fixed => fixed += 1,
            Weight::Heavy => heavy += 1,
            _ => light += 1,
        }

        if def.is_alive {
            fish += 1;
        }
    }

    let symbols: String = level.units.iter().flat_map(|u| u.symbols()).collect();
    let mut out = String::new();
    writeln!(out, "level      {}", level.name).unwrap();
    writeln!(out, "room       {} x {} cells", level.width, level.height).unwrap();
    writeln!(out, "models     {} ({fish} fish, {light} light, {heavy} heavy, {fixed} fixed)", level.model_count())
        .unwrap();
    writeln!(out, "symbols    {symbols}  (branching factor {})", symbols.chars().count()).unwrap();
    out.push_str("goals      ");
    for (i, def) in level.models[..level.model_count()].iter().enumerate() {
        if def.goal != GoalKind::No {
            write!(out, "[{i}] {}={}  ", def.kind, def.goal.name()).unwrap();
        }
    }

    out.push('\n');
    out
}

const INFO_CS: [(&str, &str); 5] = [
    (
        "start",
        "level      start\nroom       29 x 27 cells\nmodels     8 (2 fish, 6 light, 1 heavy, 1 fixed)\n\
         symbols    udlrUDLR  (branching factor 8)\ngoals      [5] fish_small=Escape  [6] fish_big=Escape  \n",
    ),
    (
        "windoze",
        "level      windoze\nroom       45 x 33 cells\nmodels     40 (4 fish, 37 light, 1 heavy, 2 fixed)\n\
         symbols    udlrUDLRWXYZwxyz  (branching factor 16)\n\
         goals      [10] fish_small=Escape  [11] fish_big=Escape  [32] fish_EXTRA-WXYZ=Escape  [33] fish_extra-wxyz=Escape  \n",
    ),
    (
        "windoze-bonus",
        "level      windoze-bonus\nroom       19 x 13 cells\nmodels     9 (2 fish, 6 light, 1 heavy, 2 fixed)\n\
         symbols    WXYZwxyz  (branching factor 8)\ngoals      [1] fish_EXTRA-WXYZ=Escape  [2] fish_extra-wxyz=Escape  \n",
    ),
    (
        "hanoi-simple",
        "level      hanoi-simple\nroom       57 x 21 cells\nmodels     19 (2 fish, 15 light, 3 heavy, 1 fixed)\n\
         symbols    udlrUDLR  (branching factor 8)\ngoals      [17] fish_small=Escape  [18] fish_big=Escape  \n",
    ),
    (
        "ending",
        "level      ending\nroom       29 x 27 cells\nmodels     8 (2 fish, 7 light, 0 heavy, 1 fixed)\n\
         symbols    udlrUDLR  (branching factor 8)\ngoals      [4] fish_small=Escape  [5] fish_big=Escape  \n",
    ),
];
