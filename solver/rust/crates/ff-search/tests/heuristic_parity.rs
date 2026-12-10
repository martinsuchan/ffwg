//! Parity of the heuristics and the reductions with the C# solver (wave 2a-ii).
//! Not a C# test file: the C# side is a scratch console that writes the same
//! dump (see `FF_HEURISTIC_CS` below). For every level file in solver/levels it
//! records the LevelReduction sets (Safe, Compute, Verified with the archive's
//! and with the best solution), checksums of the RelaxedDistance tables
//! (to_exit with and without free fall and plugs, to_cell, ExitHeuristic's
//! fish_exit), and along the best solution, in every state: the ExitHeuristic
//! estimate and item bound, the WorkHeuristic estimate (penalty 5, rebuilt per
//! state) and digests of StuckAnalysis (mobile, solid, can_still_leave with the
//! fish anywhere). A* node counts depend on all of these being bit-identical.
//!
//! `FF_HEURISTIC_CS` names the C# dump; without it every case is inconclusive
//! (ignored). `FF_HEURISTIC_RS` additionally writes the Rust dump to that path.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use ff_physics::{GoalKind, Level, Room};
use ff_search::exit_heuristic::ExitHeuristic;
use ff_search::level_reduction::LevelReduction;
use ff_search::relaxed_distance::{Plug, RelaxedDistance};
use ff_search::stuck_analysis::{ShapeTables, StuckAnalysis};
use ff_search::work_heuristic::WorkHeuristic;
use ff_testkit::{Completion, Trial, ignorable, inconclusive, run};

const FNV_OFFSET: u64 = 14695981039346656037;

fn main() {
    let names = level_files();
    let mut trials: Vec<Trial> = Vec::new();
    for name in names {
        trials.push(ignorable(format!("HeuristicParity::matches_csharp::{name}"), move || {
            let Some(expected) = csharp_blocks() else {
                return inconclusive("set FF_HEURISTIC_CS to the C# heuristic dump to compare");
            };

            let actual = dump(&name);
            if let Ok(dir) = std::env::var("FF_HEURISTIC_RS") {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(std::path::Path::new(&dir).join(format!("{name}.txt")), &actual).unwrap();
            }

            let expected = expected.get(&name).unwrap_or_else(|| panic!("{name}: not in the C# dump"));
            for (a, e) in actual.lines().zip(expected.lines()) {
                assert_eq!(a, e, "{name}: first differing line");
            }
            assert_eq!(actual.lines().count(), expected.lines().count(), "{name}: line count");
            Ok(Completion::Completed)
        }));
    }

    run(trials);
}

/// Level files in solver/levels (index.json and images.json excluded), ordinal order.
fn level_files() -> Vec<String> {
    let dir = ff_testkit::corpus().levels_dir();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .filter(|n| n != "index" && n != "images")
        .collect();
    names.sort();
    names
}

/// The C# dump split into one block per level (`level <name>` line first).
fn csharp_blocks() -> Option<&'static HashMap<String, String>> {
    static BLOCKS: OnceLock<Option<HashMap<String, String>>> = OnceLock::new();
    BLOCKS
        .get_or_init(|| {
            let path = std::env::var("FF_HEURISTIC_CS").ok()?;
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")).replace("\r\n", "\n");
            let mut blocks = HashMap::new();
            for block in text.split("level ").skip(1) {
                let name = block.lines().next().unwrap().to_string();
                blocks.insert(name, format!("level {block}"));
            }
            Some(blocks)
        })
        .as_ref()
}

fn bits(values: &[bool]) -> impl Iterator<Item = i32> + '_ {
    values.iter().map(|&b| b as i32)
}

fn mix(mut h: u64, values: impl IntoIterator<Item = i32>) -> u64 {
    for v in values {
        for b in v.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(1099511628211);
        }
    }
    h
}

fn fnv(values: impl IntoIterator<Item = i32>) -> String {
    format!("{:016x}", mix(FNV_OFFSET, values))
}

fn table(level: &Level, d: &RelaxedDistance) -> String {
    let mut values = Vec::new();
    for y in 0..level.height {
        for x in 0..level.width {
            for f in 0..2 {
                values.push(d.at(x, y, f == 0));
            }
        }
    }
    let finite: Vec<i32> = values.iter().copied().filter(|&v| v < RelaxedDistance::UNREACHABLE).collect();
    let max = finite.iter().copied().max().unwrap_or(-1);
    format!("{}/{}/{}", fnv(values.iter().copied()), finite.len(), max)
}

fn join(values: &[usize]) -> String {
    values.iter().map(usize::to_string).collect::<Vec<_>>().join(",")
}

fn dump(name: &str) -> String {
    let corpus = ff_testkit::corpus();
    let level = Arc::new(corpus.load_level(name).unwrap());
    let best = corpus.try_read_solution(name);
    let orig = corpus.try_read_original_solution(name);
    let mut out = String::new();
    writeln!(out, "level {name}").unwrap();

    let reductions = [
        ("safe", LevelReduction::safe(&level).unwrap()),
        ("compute", LevelReduction::compute(&level).unwrap()),
        ("verified-orig", LevelReduction::verified(&level, orig.as_deref()).unwrap()),
        ("verified-best", LevelReduction::verified(&level, best.as_deref()).unwrap()),
    ];
    for (tag, r) in &reductions {
        writeln!(
            out,
            "reduction {tag} mobile={} frozen={} walls={} keysize={}",
            join(&r.mobile_models),
            join(&r.frozen_models),
            fnv(bits(&r.walls)),
            r.state_key_size()
        )
        .unwrap();
        let flags: Vec<i32> = (0..level.models.len()).map(|i| r.is_frozen(i) as i32).collect();
        writeln!(out, "  isfrozen={} tostring={r}", fnv(flags)).unwrap();
    }

    let red = &reductions[3].1;
    let wall_grid = RelaxedDistance::build_wall_grid(&level);
    writeln!(out, "wallgrid {}", fnv(bits(&wall_grid))).unwrap();
    let plugs = RelaxedDistance::plugs(&level);
    let plug_text: Vec<String> = plugs
        .iter()
        .map(|(m, p)| {
            let mut cells: Vec<i32> = p.cells.iter().copied().collect();
            cells.sort();
            let cells: Vec<String> = cells.iter().map(i32::to_string).collect();
            format!("{m}:{:?}:{}", p.dir, cells.join(","))
        })
        .collect();
    writeln!(out, "plugs {}", plug_text.join(" ")).unwrap();
    let plug_arr: Vec<Plug> = plugs.into_iter().map(|(_, p)| p).collect();
    for i in 0..level.model_count() {
        if !matches!(level.models[i].goal, GoalKind::Escape | GoalKind::Out) {
            continue;
        }
        let fish = level.models[i].is_alive;
        let d = RelaxedDistance::to_exit(&level, i, &red.walls, !fish, if fish { Some(&plug_arr) } else { None });
        let plain = RelaxedDistance::to_exit(&level, i, &wall_grid, false, None);
        let fall = RelaxedDistance::to_exit(&level, i, &wall_grid, true, None);
        writeln!(
            out,
            "dist {i} exit={} plain={} fall={}",
            table(&level, &d),
            table(&level, &plain),
            table(&level, &fall)
        )
        .unwrap();
    }

    for unit in level.units.iter() {
        let r0 = Room::new(level.clone()).unwrap();
        let s0 = r0.state(unit.model);
        let to_cell = RelaxedDistance::to_cell(&level, unit.model, &red.walls, s0.x as i32, s0.y as i32, s0.is_left);
        writeln!(out, "tocell {} {}", unit.model, table(&level, &to_cell)).unwrap();
    }

    let heuristic = ExitHeuristic::new(&level, red);
    let fixed_solid = StuckAnalysis::fixed_solid(&level, &Room::new(level.clone()).unwrap());
    writeln!(out, "fixedsolid {}", fnv(bits(&fixed_solid))).unwrap();
    for i in 0..level.model_count() {
        if let Some(fe) = heuristic.fish_exit(i) {
            writeln!(out, "fishexit {i} {}", table(&level, fe)).unwrap();
        }
    }

    let tables = ShapeTables::new(&level);
    let mut room = Room::new(level.clone()).unwrap();
    let (mut hs, mut ib, mut work) = (Vec::new(), Vec::new(), Vec::new());
    let (mut stuck_hash, mut stuck_solid, mut leave_hash) = (FNV_OFFSET, FNV_OFFSET, FNV_OFFSET);
    let mobile_one = StuckAnalysis::mobile(&level, &room, false);
    writeln!(out, "mobile-start {}", fnv(bits(&mobile_one))).unwrap();
    let moves: Vec<char> = best.as_deref().unwrap_or("").chars().collect();
    let mut i = 0;
    loop {
        hs.push(heuristic.estimate(&room).to_string());
        ib.push(heuristic.item_bound(&room).to_string());
        work.push(WorkHeuristic::build(&level, &room, &red.walls, 5).estimate(&room).to_string());
        let fixed = if i % 2 == 0 { Some(&fixed_solid[..]) } else { None };
        let (mob, solid) = StuckAnalysis::mobile_with(&level, &room, true, &tables, fixed);
        stuck_hash = mix(stuck_hash, bits(&mob));
        stuck_solid = mix(stuck_solid, bits(&solid));
        for unit in level.units.iter() {
            if matches!(level.models[unit.model].goal, GoalKind::Escape | GoalKind::Out) {
                leave_hash = mix(leave_hash, bits(&StuckAnalysis::can_still_leave(&level, &room, &solid, unit.model)));
            }
        }

        if i >= moves.len() || !room.apply_move(moves[i]) {
            break;
        }
        i += 1;
    }

    writeln!(out, "h {}", hs.join(",")).unwrap();
    writeln!(out, "itembound {}", ib.join(",")).unwrap();
    writeln!(out, "work5 {}", work.join(",")).unwrap();
    writeln!(out, "stuck mobile={stuck_hash:016x} solid={stuck_solid:016x} leave={leave_hash:016x}").unwrap();
    out
}
