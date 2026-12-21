//! `ffsolve solve <level>` and `solve --all` / `--levels-list a,b,c`
//! (Program.cs `Solve`, `ReportOriginalSolution`, `SolveBatch`,
//! `ParseMemoryLimit`, `LimitText`): plain A* with the C# options, defaults and
//! output text.
//!
//! Not ported: `--macro`, `--items`, `--layouts` (the experimental solvers)
//! and `--view*` (the live view); they print "not supported in ffsolve-rs" and
//! exit 2. Every run is recorded into `docs/ff1-results.csv` as in C# unless `--no-record`: the level's own row, plus, for a
//! hand-simplified level whose answer replays on its source, the source's row
//! (unproven, no bound).
//!
//! `--corridor` (solver/docs/044) runs the same A* on the level narrowed to a
//! corridor around its best known solution (ff-search `corridor`): never
//! recorded, the answer replayed on the original level, no optimality claim
//! for the level.
//!
//! `--layers` (solver/docs/050) runs ff-search's `layer_search` instead of A*: is
//! there a solution of at most `--bound` moves? By default one move less than the
//! known solution, so that a "no" proves that one shortest. briefcase, where the level's
//! script plays a part itself, can only be solved this way (solver/docs/052).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ff_physics::{Corpus, Level, LevelLoader, Room, SolutionValidator};
use ff_search::corridor::Corridor;
use ff_search::layer_search::{self, LayerOptions, Outcome};
use ff_search::level_reduction::LevelReduction;
use ff_search::memory_guard::MemoryGuard;
use ff_search::solver::{PartialOrderMode, ProgressFn, SolveOptions, Solver};
use ff_search::tutorial::{self, Tutorial};

use crate::cli::{
    CommandResult, has_flag, pad_left, pad_right, parse_int, parse_long, read_all_text, read_saved_moves, take_option,
};
use crate::format::{cs_round, fixed, n0};
use crate::results_file::{LevelResult, ResultsFile, today_utc};
use crate::{errln, outln};

/// Levels whose Lua scripting takes over play (docs/031, docs/035): skipped by batch runs.
fn is_scripted(level: &str) -> bool {
    matches!(level, "briefcase" | "windoze")
}

/// What to say when a level with a tutorial is given to a search that ignores it.
pub(crate) fn needs_layers(level: &str) -> String {
    format!("{level}: a tutorial plays a part of this level, and only 'solve {level} --layers' knows it")
}

/// Whether the moves solve the level in the game.
fn is_solution(level: &Arc<Level>, tutorial: Option<Tutorial>, moves: &str) -> ff_physics::Result<bool> {
    let mut room = Room::new(Arc::clone(level))?;
    Ok(match tutorial {
        Some(t) => t.allows(&mut room, moves),
        None => SolutionValidator::validate(&mut room, moves).solved,
    })
}

/// C# `Environment.ProcessorCount`.
pub(crate) fn processor_count() -> i32 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as i32)
}

/// C# `double.TryParse` (invariant).
fn parse_double(text: Option<&str>) -> Option<f64> {
    text.and_then(|t| t.trim().parse::<f64>().ok())
}

pub(crate) fn solve(corpus: &Corpus, args: &[String]) -> CommandResult {
    let list = take_option(args, "--levels-list");
    let all = has_flag(args, "--all");

    for flag in ["--view", "--view-seconds", "--viewer", "--macro", "--items", "--layouts"] {
        if has_flag(args, flag) {
            errln!("{flag} is not supported in ffsolve-rs (use the C# ffsolve)");
            return Ok(2);
        }
    }

    let corridor_mode = has_flag(args, "--corridor");
    if corridor_mode && (all || list.is_some()) {
        errln!("--corridor runs on one level (not with --all or --levels-list)");
        return Ok(2);
    }

    let layers = has_flag(args, "--layers");
    if layers {
        let others = ["--all", "--levels-list", "--corridor", "--weight", "--work", "--partial-order"];
        if let Some(other) = others.into_iter().find(|f| has_flag(args, f)) {
            errln!("--layers does not go with {other}");
            return Ok(2);
        }
    } else if let Some(option) =
        ["--bound", "--table", "--table-layouts", "--forget"].into_iter().find(|f| has_flag(args, f))
    {
        errln!("{option} needs --layers");
        return Ok(2);
    }

    let main_table = match take_option(args, "--table") {
        None if !has_flag(args, "--table") => None,
        text => match parse_double(text) {
            Some(gb) if gb > 0.0 => Some((gb * 1024.0 * 1024.0 * 1024.0) as u64),
            _ => {
                errln!("--table needs a number of GB (got '{}')", text.unwrap_or(""));
                return Ok(2);
            }
        },
    };

    let main_layouts = match take_option(args, "--table-layouts") {
        None if !has_flag(args, "--table-layouts") => LayerOptions::default().main_layouts,
        _ if main_table.is_none() => {
            errln!("--table-layouts needs --table");
            return Ok(2);
        }
        text => match text.and_then(|t| t.parse::<u64>().ok()) {
            Some(layouts) if layouts > 0 => layouts,
            _ => {
                errln!("--table-layouts needs a number (got '{}')", text.unwrap_or(""));
                return Ok(2);
            }
        },
    };

    let forget = has_flag(args, "--forget");
    if forget && main_table.is_none() {
        errln!("--forget needs --table");
        return Ok(2);
    }

    if all || list.is_some() {
        return solve_batch(corpus, args, list);
    }

    if args.len() < 2 {
        errln!("solve needs a level name, --all, or --levels-list a,b,c");
        return Ok(2);
    }

    let name = &args[1];
    let tutorial = Tutorial::of(name);
    if tutorial.is_some() && !layers {
        errln!("{}", needs_layers(name));
        return Ok(2);
    }

    let weight = parse_double(take_option(args, "--weight")).unwrap_or(1.0);
    let Some((memory, max_nodes)) = parse_memory_limit(args) else {
        return Ok(2);
    };

    let seconds = take_option(args, "--seconds").and_then(parse_int).unwrap_or(0);
    let out_path = take_option(args, "--out");
    let quiet = has_flag(args, "--quiet");
    // ff1-results.csv holds searches of the real level (solver/docs/042, 050): a
    // corridor run is never recorded.
    let record = !has_flag(args, "--no-record") && !corridor_mode;

    let mut level = Arc::new(corpus.load_level(name)?);
    let mut known = corpus.try_read_solution(name);
    let raw = LevelLoader::load_file(corpus.level_path(name))?;

    // --corridor: search the level narrowed around a known solution instead.
    let original = Arc::clone(&level);
    let mut corridor: Option<(Corridor, String)> = None;
    if corridor_mode {
        let (moves, source) = match take_option(args, "--corridor-from") {
            Some(file) => {
                let moves = read_saved_moves(&read_all_text(file)?).ok_or_else(|| format!("{file}: no saved_moves"))?;
                (moves, file.to_string())
            }
            None => match known.clone() {
                Some(moves) => (moves, "legacy/solution".to_string()),
                None => {
                    errln!(
                        "--corridor needs a known solution of '{name}': none in legacy/solution (pass --corridor-from <file.lua>)"
                    );
                    return Ok(2);
                }
            },
        };

        let margin = match take_option(args, "--margin") {
            None => 1,
            Some(text) => match parse_int(text) {
                Some(m) if m >= 0 => m,
                _ => {
                    errln!("--margin needs a whole number of cells, 0 or more (got '{text}')");
                    return Ok(2);
                }
            },
        };

        let built = Corridor::build(&raw, &level, &moves, margin)?;
        if let Some(path) = take_option(args, "--corridor-json") {
            std::fs::write(path, LevelLoader::to_json(&built.json))?;
        }

        level = Arc::clone(&built.level);
        known = Some(moves);
        corridor = Some((built, source));
    }

    // --layers: the known solution, if it replays, and the length to look for.
    let mut bound = 0;
    if layers {
        if let Some(moves) = &known
            && !is_solution(&level, tutorial, moves)?
        {
            known = None;
        }

        let shorter = known.as_ref().map(|m| m.chars().count() as i32 - 1);
        let best = corpus.hall_of_fame().get(name).map(|b| b.0);
        bound = match take_option(args, "--bound") {
            Some(text) => match parse_int(text) {
                Some(b) if b >= 0 => b,
                _ => {
                    errln!("--bound needs a number of moves (got '{text}')");
                    return Ok(2);
                }
            },
            None => match [shorter, best].into_iter().flatten().min() {
                Some(b) => b,
                None => {
                    errln!("--layers needs --bound N for '{name}': no solution of it is known");
                    return Ok(2);
                }
            },
        };
    }

    let reduction = LevelReduction::verified(&level, known.as_deref())?;
    let partial_order = match take_option(args, "--partial-order") {
        Some("pairwise") => PartialOrderMode::Pairwise,
        Some("sleep") | Some("") => PartialOrderMode::SleepSets,
        _ => PartialOrderMode::Off,
    };

    let work_penalty = take_option(args, "--work").and_then(parse_int).unwrap_or(0);
    let detect_stuck = !has_flag(args, "--no-stuck");
    let stuck_distances = !has_flag(args, "--no-stuck-dist");
    let merge_identical = !has_flag(args, "--no-merge");
    let skip_reversals = !has_flag(args, "--no-skip-reversals");

    outln!("level      {name} ({}x{})", level.width, level.height);
    if let Some((c, source)) = &corridor {
        outln!(
            "corridor   margin {} from {source}: kept {}/{} water cells, {}/{} items move, {} frozen, +{} wall cells",
            c.margin,
            c.kept_water_cells,
            c.water_cells,
            c.moved_items,
            c.items,
            c.frozen.len(),
            c.wall_cells
        );
        if let Some(path) = take_option(args, "--corridor-json") {
            outln!("           written to {path}");
        }
    } else {
        report_original_solution(corpus, raw.source_level.as_deref(), &level);
    }
    if let Some(t) = tutorial {
        let ((x, y), (big_x, big_y)) = (t.small, t.big);
        outln!(
            "tutorial   takes over with the fish at ({x},{y}) and ({big_x},{big_y}), for {} moves: {}",
            t.moves.len(),
            t.moves
        );
    }
    outln!("reduction  {reduction}");
    outln!(
        "search     {}, {}{}{}{}{}{}",
        if layers {
            format!("layer by layer, at most {bound} moves")
        } else {
            format!("per-symbol A*, weight {weight}")
        },
        limit_text(max_nodes, memory.as_deref()),
        if seconds > 0 { format!(", {seconds}s limit") } else { String::new() },
        if partial_order != PartialOrderMode::Off {
            format!(", partial-order {partial_order:?}")
        } else {
            String::new()
        },
        if work_penalty > 0 {
            format!(", item toll {work_penalty} (not admissible - no shortest proof)")
        } else {
            String::new()
        },
        if detect_stuck {
            if stuck_distances { "" } else { ", no stuck-wall distances" }
        } else {
            ", no stuck-item detection"
        },
        if merge_identical { "" } else { ", identical items kept apart" }
    );

    // Plain A* expands in parallel by default (docs/019); same answer and
    // counts as one thread at weight 1.
    let threads = take_option(args, "--threads").and_then(parse_int).map_or_else(processor_count, |t| t.max(1));
    outln!();

    let time_limit = if seconds > 0 { Some(Duration::from_secs(seconds as u64)) } else { None };
    let progress: Option<ProgressFn> = if quiet { None } else { Some(Arc::new(|line: &str| outln!("{line}"))) };
    let progress_seconds = parse_double(take_option(args, "--progress")).unwrap_or(1.0);

    let found = if layers {
        let options = LayerOptions {
            bound,
            threads: threads as usize,
            memory,
            max_nodes,
            time_limit,
            progress,
            progress_seconds,
            detect_stuck,
            stuck_distances,
            merge_identical_items: merge_identical,
            skip_reversals,
            main_table,
            main_layouts,
            forget,
            ..LayerOptions::default()
        };
        run_layers(corpus, name, &level, &reduction, &options, known.as_deref(), record)?
    } else {
        let options = SolveOptions {
            weight,
            max_nodes,
            memory,
            time_limit,
            progress,
            progress_seconds,
            partial_order,
            work_penalty,
            detect_stuck,
            stuck_distances,
            merge_identical_items: merge_identical,
            skip_reversals,
            threads,
            ..SolveOptions::default()
        };
        run_astar(corpus, name, &level, reduction, &options, record)?
    };
    let Some(moves) = found.moves.as_deref() else {
        return Ok(1);
    };

    if let Some(t) = tutorial
        && !t.allows(&mut Room::new(Arc::clone(&level))?, moves)
    {
        errln!("BUG: the solver's answer ignores the level's tutorial");
        return Ok(3);
    }

    // Never report a solution on the search's word - replay it.
    let check = SolutionValidator::validate(&mut Room::new(Arc::clone(&level))?, moves);
    if !check.solved {
        errln!("BUG: the solver's answer does not solve the level ({})", check.error.as_deref().unwrap_or(""));
        return Ok(3);
    }

    let length = moves.chars().count();

    // A corridor's walls can hold up what the real level lets fall: the answer
    // counts only if it replays on the original.
    if let Some((c, _)) = &corridor {
        let on_original = SolutionValidator::validate(&mut Room::new(Arc::clone(&original))?, moves);
        if !on_original.solved {
            outln!(
                "source     DOES NOT solve '{name}' ({}) - only valid inside the corridor, nothing saved",
                on_original.error.as_deref().unwrap_or("played out unsolved")
            );
            outln!("solution   {length} moves in the corridor (margin {})", c.margin);
            outln!();
            outln!("{moves}");
            return Ok(1);
        }

        outln!("source     also solves '{name}' - the corridor's answer is a solution of the level");
    }

    // A hand-simplified level is a search aid, not the game: replay the answer
    // on the level it came from.
    if let Some(origin) = raw.source_level.as_deref()
        && corpus.has_level(origin)
    {
        let original = Arc::new(corpus.load_level(origin)?);
        let on_original = SolutionValidator::validate(&mut Room::new(Arc::clone(&original))?, moves);
        let solves_original = is_solution(&original, Tutorial::of(origin), moves)?;
        if solves_original {
            outln!("source     also solves '{origin}' - the simplification did not change the answer");
        } else {
            outln!(
                "source     DOES NOT solve '{origin}' ({}) - this answer is only valid for the simplified room",
                on_original.error.as_deref().unwrap_or("played out unsolved, or against its tutorial")
            );
        }

        if solves_original && record {
            // A solution that replays on the real level IS a solution to the
            // real level, so it belongs on that row. Optimality does not carry
            // across (a different state space), hence proven false and no bound.
            ResultsFile::record(
                corpus,
                origin,
                LevelResult {
                    moves: moves.encode_utf16().count() as i32,
                    proven: false,
                    method: found.method.to_string(),
                    source: name.clone(),
                    status: "solved".to_string(),
                    seconds: cs_round(found.elapsed.as_secs_f64(), 1),
                    recorded: today_utc(),
                    ..LevelResult::default()
                },
            )?;

            outln!(
                "           recorded against '{origin}' as well{}",
                if out_path.is_none() {
                    format!(" - save the moves with:  --out solutions\\{origin}.lua")
                } else {
                    String::new()
                }
            );
        }
    }

    // A simplified room is measured against the solution of the level it came from.
    let reference =
        corpus.try_read_solution(raw.source_level.as_deref().unwrap_or(name)).map_or(-1, |b| b.chars().count() as i64);
    let length = length as i64;
    let compared = if reference < 0 {
        String::new()
    } else if length < reference {
        format!("  ({} SHORTER than the bundled {reference})", reference - length)
    } else if length == reference {
        format!("  (matches the bundled {reference})")
    } else {
        format!("  ({} longer than the bundled {reference})", length - reference)
    };

    let optimality = match (&corridor, found.optimal) {
        (Some((c, _)), true) => {
            format!(", shortest within the corridor (margin {}) - no proof for the level", c.margin)
        }
        (None, true) => ", PROVABLY SHORTEST".to_string(),
        (_, false) => ", not proven optimal".to_string(),
    };
    outln!("solution   {length} moves - verified{optimality}{compared}");
    outln!();
    outln!("{moves}");

    if let Some(path) = out_path {
        std::fs::write(path, format!("\nsaved_moves = '{moves}'\n"))?;
        outln!("written to {path}");
    }

    Ok(0)
}

/// What a search came to: the moves to report, if any.
struct Found {
    moves: Option<String>,
    optimal: bool,
    elapsed: Duration,
    method: &'static str,
}

fn run_astar(
    corpus: &Corpus,
    name: &str,
    level: &Arc<Level>,
    reduction: LevelReduction,
    options: &SolveOptions,
    record: bool,
) -> Result<Found, Box<dyn std::error::Error>> {
    let mut solver = Solver::new(level, Some(reduction))?;
    let result = solver.solve(options);

    outln!(
        "{}: expanded {}, stored {}, f={}, {} s",
        result.status,
        n0(result.expanded),
        n0(result.states_stored as i64),
        result.deepest_f,
        fixed(result.elapsed.as_secs_f64(), 1)
    );
    if !result.solved() {
        // What ff1-results.xlsx extrapolates its estimates from (solver/docs/042).
        let growth = solver.growth();
        if growth > 0.0 {
            outln!("growth     x{} expansions per +1 of f near the end of the run", fixed(growth, 4));
        } else {
            outln!("growth     unknown (the run was too short to measure it)");
        }
    }

    if record {
        ResultsFile::record(corpus, name, LevelResult::from_solve(&result, &solver))?;
    }

    Ok(Found { moves: result.moves, optimal: result.optimal, elapsed: result.elapsed, method: "astar" })
}

/// `--layers`. If there is no solution within the bound and `known` is one move
/// longer, the known solution is the answer, and proven.
fn run_layers(
    corpus: &Corpus,
    name: &str,
    level: &Arc<Level>,
    reduction: &LevelReduction,
    options: &LayerOptions,
    known: Option<&str>,
    record: bool,
) -> Result<Found, Box<dyn std::error::Error>> {
    let result = match Tutorial::of(name) {
        Some(t) => tutorial::solve(level, reduction, &t, options)?,
        None => layer_search::solve(level, reduction, options)?,
    };
    outln!(
        "{}: expanded {}, stored {}, {} item layouts, {} ({} B/state), {} s",
        result.status,
        n0(result.expanded as i64),
        n0(result.stored as i64),
        n0(result.layouts as i64),
        MemoryGuard::gb(result.bytes as i64),
        fixed(result.bytes as f64 / result.stored as f64, 1),
        fixed(result.elapsed.as_secs_f64(), 1)
    );
    let moves = match result.outcome {
        Outcome::Solved => result.moves.clone(),
        Outcome::Exhausted => known.filter(|m| m.chars().count() as i32 == result.least_moves).map(str::to_string),
        Outcome::Stopped => None,
    };
    if moves.is_none() {
        outln!("bound      every solution has at least {} moves", result.least_moves);
    } else if result.moves.is_none() {
        outln!(
            "known      so the known solution below is a shortest one (--bound {} finds our own)",
            result.least_moves
        );
    }

    // A stopped search knows little: its bound is only the layers it finished.
    if record && result.outcome != Outcome::Stopped {
        ResultsFile::record(corpus, name, LevelResult::from_layers(&result, moves.as_deref()))?;
    }

    Ok(Found { optimal: moves.is_some(), moves, elapsed: result.elapsed, method: "layers" })
}

/// For a hand-simplified level, replays the original level's own solution on
/// the simplified room before the search starts (a failure is not an error).
fn report_original_solution(corpus: &Corpus, source_level: Option<&str>, level: &Arc<Level>) {
    let Some(origin) = source_level else { return };
    if !corpus.has_level(origin) {
        return;
    }

    let Some(moves) = corpus.try_read_solution(origin) else { return };
    let Ok(mut room) = Room::new(Arc::clone(level)) else { return };
    let replay = SolutionValidator::validate(&mut room, &moves);
    let count = moves.chars().count();
    if replay.solved {
        outln!(
            "source     '{origin}' - its {count}-move solution still solves this room, so the edit kept the original path (and that is an upper bound)"
        );
    } else {
        outln!(
            "source     '{origin}' - its {count}-move solution NO LONGER solves this room ({}); the edit changed the puzzle",
            replay.error.as_deref().unwrap_or("played out unsolved")
        );
    }
}

/// Solves many levels at once, one per worker thread, sharing one memory
/// guard: when memory runs out, the level holding the most stops.
fn solve_batch(corpus: &Corpus, args: &[String], list: Option<&str>) -> CommandResult {
    let weight = parse_double(take_option(args, "--weight")).unwrap_or(1.0);
    let Some((memory, max_nodes)) = parse_memory_limit(args) else {
        return Ok(2);
    };

    let seconds = take_option(args, "--seconds").and_then(parse_int).unwrap_or(60);
    let work_penalty = take_option(args, "--work").and_then(parse_int).unwrap_or(0);
    let detect_stuck = !has_flag(args, "--no-stuck");
    let stuck_distances = !has_flag(args, "--no-stuck-dist");
    let merge_identical = !has_flag(args, "--no-merge");
    let skip_reversals = !has_flag(args, "--no-skip-reversals");
    let out_dir = take_option(args, "--out-dir");
    let parallel = take_option(args, "--parallel").and_then(parse_int).unwrap_or_else(|| processor_count().clamp(1, 4));
    let threads_per_level = take_option(args, "--threads").and_then(parse_int).map_or(1, |t| t.max(1));
    // Workers interleave, so batch progress is prefixed with the level and paced slower.
    let progress_seconds = parse_double(take_option(args, "--progress")).unwrap_or(10.0);
    let record = !has_flag(args, "--no-record");

    let levels: Vec<String> = match list {
        Some(list) => list.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect(),
        None => corpus.levels_with_solutions()?.into_iter().filter(|l| !is_scripted(l)).collect(),
    };

    if let Some(level) = levels.iter().find(|l| Tutorial::of(l).is_some()) {
        errln!("{}", needs_layers(level));
        return Ok(2);
    }

    if let Some(dir) = out_dir {
        std::fs::create_dir_all(dir)?;
    }

    outln!(
        "solving {} level(s), {parallel} at a time (weight {weight}, {}, {seconds}s each, progress every {}s{})",
        levels.len(),
        limit_text(max_nodes, memory.as_deref()),
        fixed(progress_seconds, 0),
        if work_penalty > 0 { format!(", item toll {work_penalty}") } else { String::new() }
    );
    outln!();

    let console = Arc::new(Mutex::new(()));
    // The first ff1-results.csv write that failed: C# lets that exception end the
    // batch (Parallel.ForEach starts no new level, then rethrows).
    let failed: Mutex<Option<std::io::Error>> = Mutex::new(None);
    let counts = Counts::default();
    let next = AtomicUsize::new(0);
    let started = Instant::now();

    let base = SolveOptions {
        weight,
        max_nodes,
        memory,
        work_penalty,
        detect_stuck,
        stuck_distances,
        merge_identical_items: merge_identical,
        skip_reversals,
        // Levels already run side by side here; threads per level only on request.
        threads: threads_per_level,
        time_limit: Some(Duration::from_secs(seconds.max(0) as u64)),
        progress_seconds,
        ..SolveOptions::default()
    };

    std::thread::scope(|scope| {
        for _ in 0..parallel.max(1) {
            scope.spawn(|| {
                loop {
                    if failed.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                        break;
                    }

                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(name) = levels.get(i) else { break };

                    let mut options = base.clone();
                    if progress_seconds > 0.0 {
                        let console = Arc::clone(&console);
                        let prefix = pad_right(name, 14);
                        options.progress = Some(Arc::new(move |text: &str| {
                            let _held = console.lock().unwrap_or_else(|e| e.into_inner());
                            outln!("{prefix}{text}");
                        }));
                    }

                    // The level's solver is dropped inside, so its memory is
                    // back before the next reading of a shared guard.
                    let mut entry: Option<LevelResult> = None;
                    let outcome = catch_unwind(AssertUnwindSafe(|| {
                        solve_one(corpus, name, &options, out_dir, &counts, &mut entry)
                    }));
                    let line = match outcome {
                        Ok(Ok(line)) => line,
                        Ok(Err(e)) => {
                            counts.gave_up.fetch_add(1, Ordering::Relaxed);
                            format!("{} {}  {e}", pad_right(name, 14), pad_left("ERR", 6))
                        }
                        Err(payload) => {
                            counts.gave_up.fetch_add(1, Ordering::Relaxed);
                            let message = payload
                                .downcast_ref::<&str>()
                                .map(|s| s.to_string())
                                .or_else(|| payload.downcast_ref::<String>().cloned())
                                .unwrap_or_else(|| "panic".to_string());
                            format!("{} {}  {message}", pad_right(name, 14), pad_left("ERR", 6))
                        }
                    };

                    let _held = console.lock().unwrap_or_else(|e| e.into_inner());

                    // Saved as each level lands rather than once at the end: a
                    // long batch is likely to be interrupted. Keep-best merging,
                    // but --no-record still does what it says.
                    if let Some(entry) = entry
                        && record
                        && let Err(e) = ResultsFile::record(corpus, name, entry)
                    {
                        failed.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
                        break;
                    }

                    let done = counts.done.fetch_add(1, Ordering::Relaxed) + 1;
                    outln!("[{}/{}] {line}", pad_left(&done.to_string(), 3), levels.len());
                }
            });
        }
    });

    if let Some(e) = failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e.into());
    }

    outln!();
    outln!(
        "{} solved ({} proven shortest, {} shorter than bundled), {} unfinished - {} min wall clock",
        counts.solved.load(Ordering::Relaxed),
        counts.optimal.load(Ordering::Relaxed),
        counts.shorter.load(Ordering::Relaxed),
        counts.gave_up.load(Ordering::Relaxed),
        fixed(started.elapsed().as_secs_f64() / 60.0, 1)
    );

    Ok(0)
}

#[derive(Default)]
struct Counts {
    solved: AtomicI32,
    optimal: AtomicI32,
    shorter: AtomicI32,
    gave_up: AtomicI32,
    done: AtomicI32,
}

/// One level of a batch: its result line. `entry` gets the ff1-results.csv entry
/// as soon as the search ends (C# records it even if a later step throws).
fn solve_one(
    corpus: &Corpus,
    name: &str,
    options: &SolveOptions,
    out_dir: Option<&str>,
    counts: &Counts,
    entry: &mut Option<LevelResult>,
) -> Result<String, Box<dyn std::error::Error>> {
    let level = Arc::new(corpus.load_level(name)?);
    let known = corpus.try_read_solution(name);
    let mut solver = Solver::new(&level, Some(LevelReduction::verified(&level, known.as_deref())?))?;
    let result = solver.solve(options);
    *entry = Some(LevelResult::from_solve(&result, &solver));
    drop(solver);

    let padded = pad_right(name, 14);
    let Some(moves) = result.moves.as_deref() else {
        counts.gave_up.fetch_add(1, Ordering::Relaxed);
        return Ok(format!(
            "{padded} {}  {} (bound f={}, {}s)",
            pad_left("-", 6),
            result.status,
            result.deepest_f,
            fixed(result.elapsed.as_secs_f64(), 0)
        ));
    };

    if !SolutionValidator::validate(&mut Room::new(Arc::clone(&level))?, moves).solved {
        counts.gave_up.fetch_add(1, Ordering::Relaxed);
        return Ok(format!("{padded} {}  the answer does not replay", pad_left("BUG", 6)));
    }

    counts.solved.fetch_add(1, Ordering::Relaxed);
    let len = moves.chars().count() as i64;
    if result.optimal {
        counts.optimal.fetch_add(1, Ordering::Relaxed);
    }

    let vs = match &known {
        None => String::new(),
        Some(k) => {
            let k = k.chars().count() as i64;
            if len < k {
                counts.shorter.fetch_add(1, Ordering::Relaxed);
                format!("  {} SHORTER than {k}", k - len)
            } else if len == k {
                format!("  matches {k}")
            } else {
                format!("  {} longer than {k}", len - k)
            }
        }
    };

    if let Some(dir) = out_dir {
        std::fs::write(Path::new(dir).join(format!("{name}.lua")), format!("\nsaved_moves = '{moves}'\n"))?;
    }

    Ok(format!(
        "{padded} {}  {}{vs}  ({}s)",
        pad_left(&len.to_string(), 6),
        if result.optimal { "shortest" } else { "found   " },
        fixed(result.elapsed.as_secs_f64(), 0)
    ))
}

/// C# `ParseMemoryLimit`: `--memory auto|max|off|GB` (default auto) and
/// `--nodes N` (0 = none; `--memory off` without `--nodes` = 20,000,000).
/// `None` after printing the usage error.
fn parse_memory_limit(args: &[String]) -> Option<(Option<Arc<MemoryGuard>>, i64)> {
    let text = take_option(args, "--memory").unwrap_or("auto");
    let guard = match text {
        "auto" => Some(MemoryGuard::auto()),
        "max" => Some(MemoryGuard::max()),
        "off" => None,
        _ => match parse_double(Some(text)) {
            Some(gb) if gb > 0.0 => Some(MemoryGuard::fixed((gb * 1024.0 * 1024.0 * 1024.0) as i64)),
            _ => None,
        },
    };

    if guard.is_none() && text != "off" {
        errln!("--memory needs auto, max, off or a number of GB (got '{text}')");
        return None;
    }

    let max_nodes = match take_option(args, "--nodes").and_then(parse_long) {
        Some(n) => {
            if n <= 0 {
                i64::MAX
            } else {
                n
            }
        }
        None => {
            if guard.is_none() {
                20_000_000
            } else {
                i64::MAX
            }
        }
    };

    Some((guard, max_nodes))
}

/// C# `LimitText`: the node and memory limits for a run's header.
fn limit_text(max_nodes: i64, memory: Option<&MemoryGuard>) -> String {
    let nodes =
        if max_nodes == i64::MAX { "no node limit".to_string() } else { format!("node limit {}", n0(max_nodes)) };
    match memory {
        Some(guard) => format!("{nodes}, memory {}", guard.describe()),
        None => nodes,
    }
}
