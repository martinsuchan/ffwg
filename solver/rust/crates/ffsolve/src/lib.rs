//! `ffsolve-rs`, the console front end of the Rust solver port (port of
//! `solver/src/FishFillets.Cli/Program.cs`). The binary is a thin wrapper
//! around [`run`] so commands can be tested in-process.
//!
//! Exit codes follow the C# `ffsolve`: 0 success, 1 a command's own failure
//! (e.g. `verify` with a failed level), 2 usage error or unknown command, 3 an
//! error raised while running a command (C#'s catch-all: an exception there, an
//! `Err` or a panic here). `scripts\build-solver-rs.ps1` relies on 2 =
//! "unknown command" to skip its smoke test for a command not yet ported.

pub mod alloc;
pub mod cli;
mod commands;
pub mod deep_run;
pub mod dotnet_random;
pub mod format;
pub mod grow_policy;
pub mod known_window;
pub mod power_throttling;
pub mod results_estimate;
pub mod results_file;
pub mod results_workbook;
pub mod sheet_writer;
pub mod window_results;
pub mod windows_locale;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use ff_physics::Corpus;

use cli::{CommandResult, take_option};

#[doc(hidden)]
pub use commands::info::info_text;

/// Runs one command line (`args` without the program name, command first) and
/// returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let Some(command) = args.first() else {
        print_usage();
        return 0;
    };

    if matches!(command.as_str(), "-h" | "--help" | "help") {
        print_usage();
        return 0;
    }

    // A detached search would otherwise run in Windows' efficiency mode (power_throttling.rs).
    power_throttling::disable();

    let levels = take_option(args, "--levels").map(Path::new);
    let solutions = take_option(args, "--solutions").map(Path::new);
    let corpus = match Corpus::resolve(levels, solutions) {
        Ok(corpus) => corpus,
        Err(e) => {
            errln!("error: {e}");
            return 2;
        }
    };

    if !corpus.levels_dir().is_dir() {
        errln!(
            "levels directory not found: '{}'\nRun scripts\\export-levels.ps1 from the repo root, or pass --levels <dir>.",
            corpus.levels_dir().display()
        );
        return 2;
    }

    // C#'s catch-all: an exception becomes "error: <message>" and exit code 3.
    // Here that is an Err from the command or a panic (the engine panics where
    // C# throws InvalidOperationException). main.rs silences the default panic
    // report unless FFSOLVE_TRACE is set, as C# prints the stack only then.
    let result = catch_unwind(AssertUnwindSafe(|| dispatch(&corpus, command, args)));
    match result {
        Ok(Ok(code)) => code,
        Ok(Err(e)) => {
            errln!("error: {e}");
            3
        }
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic".to_string());
            errln!("error: {message}");
            3
        }
    }
}

fn dispatch(corpus: &Corpus, command: &str, args: &[String]) -> CommandResult {
    match command {
        "verify" => commands::verify(corpus, args),
        "smooth" => commands::smooth(corpus, args),
        "info" => commands::info(corpus, args),
        "trace" => commands::trace(corpus, args),
        "bench" => commands::bench(corpus, args),
        "improve" => commands::improve(corpus, args),
        "ladder" => commands::ladder(corpus, args),
        "solve" => commands::solve(corpus, args),
        "reduce" => commands::reduce(corpus, args),
        "results" => commands::results(corpus, args),
        _ => Ok(unknown(command)),
    }
}

fn unknown(command: &str) -> i32 {
    errln!("unknown command: {command}");
    print_usage();
    2
}

fn print_usage() {
    outln!(
        "{}",
        r#"ffsolve-rs - Fish Fillets level solver, Rust port     (full guide: solver/README.md)

SOLVE
  ffsolve-rs solve <level>          A*; provably shortest at weight 1
            [--seconds N]
            [--memory auto|max|off|GB] (auto)  run until memory runs
                           out: auto = 3/4 of the free RAM, leaving a
                           floor for other work; max = a PC left to the
                           solver - down to ~1 GB free, stops when
                           paging starts; GB = that budget; off = the
                           old 20,000,000-node default (docs/041)
            [--nodes N]    an extra node limit (0 = none)
            [--weight W]   >1 = faster, no optimality proof
            [--threads N]  parallel expansion (default: all cores;
                           same answer and counts as 1 at weight 1)
            [--no-stuck]   keep states where something is stuck for
                           good (detection is on by default - docs/020)
            [--no-stuck-dist]  keep the dead ends, but not the
                           stuck-wall distances in the estimate (docs/021)
            [--no-merge]   keep identical items apart instead of
                           storing their swaps as one state (docs/022)
            [--no-skip-reversals]  also simulate the move that just
                           undoes the last turn or fish-only step (docs/028)
            [--partial-order sleep|pairwise]  move-ordering reduction
                           (correct, but measured a net loss - docs/011)
            [--work N]     charge N extra per cell of a movable item on
                           a fish's way out (docs/013). Guides far better
                           on item-heavy rooms; gives up "shortest". ~5
            [--out FILE] [--progress SECONDS] [--quiet] [--no-record]
            (--macro, --items, --layouts and --view* are C# ffsolve only)
            [--corridor]   search only a corridor around the best known
                           solution: cells a fish or moving item ever
                           occupies, grown by --margin, the rest walled
                           off (docs/044). Not recorded; the answer is
                           replayed on the level; no proof for the level
            [--margin N] (1)  [--corridor-from FILE.lua]  [--corridor-json PATH]
  ffsolve-rs solve <level> --layers layer by layer instead of A*: is there a
                           solution of at most --bound moves? In 1/4 to
                           1/8 of A*'s memory per state (docs/050)
            [--bound N]    (one move less than the known solution, so
                           that "no" proves that one shortest). Lower
                           is cheaper and still proves a lower bound
            [--table GB]   make the main table this large at once (it
                           grows by itself otherwise, and then needs room
                           for the old one beside it). About 2.2 GB per
                           G states; leave some 4 GB for the rest
            [--table-layouts N]  item layouts to make it for (2621440).
                           States of later ones take twice the memory
            [--forget]     with --table: once full, it drops its oldest
                           states. The answer stays right, some states
                           are searched twice (docs/053)
            (and --seconds, --memory, --nodes, --threads, --no-*, --out,
            --progress, --quiet, --no-record as above)
  ffsolve-rs solve --all           every level with a reference solution
  ffsolve-rs solve --levels-list a,b,c just these
            [--parallel N] (default min(cores,4) - memory binds first)
            [--threads N]  per level (default 1 - levels run side by side)
            [--seconds N] (default 60) [--nodes N] [--out-dir DIR]
            [--memory auto|max|off|GB]  as above, one budget shared by
                           the levels; when it runs out the level
                           holding the most stops, the rest go on

IMPROVE
  ffsolve-rs improve <level>        shorten a known solution by re-solving
                                    windows of it (local shortcuts only)
            [--window N] (16) [--stride N] (1) [--nodes N] (2,000,000)
                           per window
            [--threads N]  windows side by side (default: all cores;
                           the result does not depend on it)
            [--seconds N]  stop after N s, keeping what was found
            [--no-merge]   match the window's end state exactly, not
                           up to swapped identical items
            [--no-skip-reversals]  also simulate moves that undo a
                           fast move
            [--grow N] [--max-window N]  after a full round, grow the
                           window by N and go again, until a window hits
                           a per-window limit (or --max-window). The
                           stride defaults to N: each round still covers
                           every window of the round before
            [--grow-per-start]  with --grow: a window that hits a limit
                           stops only its own start - the next sizes
                           skip that start and go on with the others,
                           until every start is stopped (docs/030)
            [--symbols S]  only windows where just these fish move,
                           searched with only these moves (windoze:
                           udlrUDLR skips the bonus window, docs/034)
            [--atomic S --atomic-touch P:T]  the one stretch of moves
                           in S is kept whole, as one move a window may
                           move: it starts where fish model P's blocked
                           push touches model T (windoze: --atomic
                           wxyzWXYZ --atomic-touch 11:4, docs/035)
            [--window-seconds N] [--window-memory GB|auto]  per-window
                           limits, as --nodes (0 = no node limit); auto =
                           3/4 of the free memory, split per thread
            [--order sequential|spread] (sequential)  from the start
                           of the solution; or spread: the first
                           windows at 1/(t+1), 2/(t+1)... of it, then
                           always the middle of the widest stretch
                           not yet searched
            [--own-length] each start finds the length of its window by
                           itself: longer after a window that holds
                           nothing, shorter after one that takes too many
                           nodes. The nodes per window grow from 20,000 up
                           to --nodes. Not with --window, --stride, --grow,
                           --deep, --symbols or --atomic (docs/058)
            [--idle N]     with --own-length: go on until N s bring no
                           shorter solution
            [--heuristic full|walls|manhattan] (full)  the window
                           bound: the fish's distance around the walls
                           and the items' pushes still needed (full),
                           the fish alone (walls), or straight lines
            [--state FILE] every window searched, kept across runs:
                           a rerun skips what it covers
            [--resume]     start from --out if it holds a solution
            [--no-window-record]  do not add the rounds to
                           docs/window-results.csv (and .xlsx)
            [--window-log FILE]  one line per window searched, to the
                           console and appended to FILE as CSV: outcome,
                           bound reached, nodes, stored states, seconds
            [--moves S] [--out FILE] (rewritten after every pass that
                           shortens the solution) [--quiet] [--no-record]
  ffsolve-rs improve <level> --deep windows only around the sites where the
                                    solution differs from the game's
                                    original (docs/032), each site centred
                                    and padded; nearby sites merge;
                                    each site climbs on its own and a
                                    free thread takes the shortest window
            [--pad N] (0)  moves on each side of a site at first
            [--grow N] (4) a site's pad grows by N/2 per side after a
                           window that finds nothing; a splice starts
                           every site over
            [--sites a-b,c-d]  these spans of the starting solution
                           instead of the diff
            [--reference FILE.lua]  diff against this (default
                           legacy/solution/old/<level>.lua)
            [--max-window N]  a site whose window would grow past it,
                           or past one that hit a limit, stops growing
            defaults: --threads 2, --nodes 0, --window-memory auto
                           (3/4 of the free memory, split per thread);
                           one row (stride 0) in window-results.csv

INSPECT
  ffsolve-rs results [--unsolved]   what has been solved, and how close
                                    the bound got on what has not
            [--rebuild]   refresh docs/ff1-results.csv, window-results.csv
                          and their .xlsx views from the corpus
            [--separator culture|comma|semicolon|tab]
                          rewrite it with that field separator; "culture"
                          is the local Windows one, which is what Excel
                          opens a CSV with. Sticks for later writes.
  ffsolve-rs verify <level> | --all | <level> --moves S
  ffsolve-rs smooth <level>         reorder a solution's moves, same length,
                                    so it reads like a person's (docs/031):
                                    the original's moves where they fit,
                                    elsewhere fewer fish switches
            [--moves S | --from FILE.lua]  (default legacy/solution)
            [--reference FILE.lua | --no-reference]  (default the
                           game's original, legacy/solution/old)
            [--out FILE]
  ffsolve-rs smooth --all [--write] every level whose original a shorter
                                    solution replaced; --write puts the
                                    result in legacy/solution and
                                    solver/solutions
  ffsolve-rs trace <level>          every model's state after every move, as
                                    JSON lines - the ground truth the
                                    transformer/ tree is checked against
            [--moves S | --from FILE.lua]  (default legacy/solution)
            [--walks K --length L] (0, 200)  K random walks instead,
                           blocked moves and deaths included
            [--seed N] (1) [--distances]  also the walls-only exit
                           distance field of every fish
            [--out FILE]   (default stdout)
  ffsolve-rs reduce <level> | --all models the analysis proves immobile
  ffsolve-rs info <level>           size, models, goals, branching factor
  ffsolve-rs ladder <level>         experiment (docs/030): per start, the
                                    growing windows searched fresh vs on
                                    one incremental table
            [--starts a,b,c | --every N] (40) [--window N] (32)
            [--grow N] (4) [--max-window N] [--threads N] (1)
            [--window-seconds N] [--window-memory GB] [--nodes N]
            [--moves S | --from FILE.lua] [--log FILE.csv]
            [--store-pruned]  the ladder also keeps the children a
                           rung leaves out: no node expanded twice
  ffsolve-rs bench <level> [--rounds N] (200)   physics replay throughput
  ffsolve-rs bench --suite          wall clock of fixed A* searches, to
            [--reps N] (3)          compare builds: per-expansion
            [--threads N] (1)       speed-up and bytes per stored state
            [--quick] [--no-stuck] [--no-stuck-dist] [--no-merge]
            [--no-skip-reversals]
            [--out FILE] [--compare FILE]  (C#'s --out files compare too)

OPTIONS (any command)
  --levels <dir>      level JSON     (default <repo>/solver/levels)
  --solutions <dir>   reference sols (default <repo>/legacy/solution)

NOTES
  Memory runs out before CPU: roughly 40-60 bytes per stored state, so
  --nodes 20000000 is about 1.5 GB. That is what --parallel is limited by.

  A level edited in ffedit records where it came from, and solve
  re-verifies its answer against that original automatically - freezing
  or deleting an item changes the physics, so an answer found on a
  simplified room may not be legal in the real one. When it does replay
  on the original, it is recorded against that level too, as a solution
  but not a proof.

  briefcase and windoze run level scripting that drives play (docs/031,
  docs/035), so a physics-only answer for them need not be reachable in
  the real game. Batch runs skip them."#
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exit_codes() {
        assert_eq!(run(&[]), 0);
        assert_eq!(run(&args(&["--help"])), 0);
        assert_eq!(run(&args(&["frobnicate"])), 2);
        assert_eq!(run(&args(&["verify"])), 2);
        assert_eq!(run(&args(&["info"])), 2);
        assert_eq!(run(&args(&["bench"])), 2);
        assert_eq!(run(&args(&["verify", "start"])), 0);
        assert_eq!(run(&args(&["verify", "start", "--moves", "u"])), 1);
        assert_eq!(run(&args(&["info", "no-such-level"])), 3);
    }
}
