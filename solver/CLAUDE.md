# solver/CLAUDE.md — the level solver

Loaded on demand when Claude touches files under `solver/`. Full command reference and
background: `solver/README.md`. Milestone log: `solver/docs/` (convention in
`solver/docs/README.md`; cite browser-port entries as "root `docs/NNN`" to stay unambiguous).

## What it is

A console solver (`ffsolve-rs` in Rust, `ffsolve` in C#/.NET 11) that finds or proves
shortest solutions for Fish Fillets levels: puzzle simulation only (move, push, fall, die, escape) plus search. No
rendering, Lua, audio or UI. Independent of `web/`; shares only the rules and level content.

**Two implementations, Rust is primary.** `rust/` (`ffsolve-rs`) is a 1:1 port with
identical node counts and outputs (docs/043). It beat .NET by more than the agreed 15 %,
so **new solver work goes into Rust**, including Rust-specific optimisations. The C# tree
stays as the frozen reference: it matches Rust at the tag `rust-parity`. C# is still the
only home of the editor (`ffedit`), the harness (`ffgame`) and the experimental solvers
(`--macro/--items/--layouts`). Both tools write the xlsx workbooks (Rust since docs/048).
Change C# only for those, or when the user asks.

```
src/FishFillets.Physics/   rules: Level, Room, ApplyMove, IsSolved (its own port of legacy/src/level)
src/FishFillets.Search/    A*, window optimiser, level reduction, stuck detection, heuristics
src/FishFillets.Cli/       `ffsolve` (solve, improve, smooth, verify, trace, results, reduce, info, ladder, bench)
src/FishFillets.Editor/    `ffedit`, WPF editor for simplifying levels + live search view (`--watch`, docs/033)
src/FishFillets.Harness/   `ffgame`, stateless text CLI for AI agents to play levels (docs/038)
tests/                     MSTest suite
rust/                      `ffsolve-rs`: 1:1 Rust port of Physics/Search/Cli, no editor/harness (rust/README.md)
levels/*.json              exported level geometry (generated, checked in); levels/images.json = live-view pictures
scenarios/*.lvl            hand-written item scenarios: tests + `ffgame` (docs/039)
solutions/                 solutions shorter than the archive's (legacy/solution/old)
docs/                      milestone log, hall of fame, ff1-results.csv, window-results.csv
report/                    solver summary page (index.html cs, en.html; render-levels.py draws img/)
```

## Build, run, test

```
scripts\build-solver.ps1              # build + regression suite (~1,660 tests, under a minute)
scripts\build-solver.ps1 -Publish     # + Native AOT exe and smoke test (needs VS C++ workload)
scripts\build-solver.ps1 -KnownBugs   # only the [TestCategory("KnownBug")] tests
dotnet run --project src\FishFillets.Cli -c Release -- <command> [options]   # from solver/
scripts\build-solver-rs.ps1           # Rust port: build + cargo test + verify smoke (-Target all|win-x64|linux-arm64|..., -KnownBugs)
scripts\compare-solvers.ps1           # interleaved C# vs Rust A/B benchmark (-Mode suite|physics|long)
```

Run cargo from inside `solver/rust` (the toolchain pin applies); cargo lives in
`~/.cargo/bin`, which may not be on PATH. The build script adds it.

For long searches use `ffsolve-rs`: since docs/047 about 21–25 bytes per state at the
limit, 1.5x–3.3x the states per GB of docs/046 (which had 13 % more than C#), and faster (1.2x the C# JIT build at the port,
docs/043; docs/045 then gained another 1.2x serially and about 3x on 12-thread long runs;
docs/046 a further 1.5x serially, while long runs are bound by the serial merge into the
store). Its state tables use its own keys (position tables + a layout table, docs/047; the
window optimiser's too since docs/049), but window ids still come from C#'s key layout
(`StateKeyCodec::legacy`), because they persist in `--state` files C# shares. To prove a
known solution shortest, use `solve <level> --layers` (docs/050, docs/051): 3-9 bytes per state and
about 2x A*'s speed, but it needs the known length as a bound. If the states do not fit, add
`--table GB --forget` (docs/053). briefcase has a search of its own there,
which counts the moves of the level's tutorial; any other search finds 219 moves nobody can play (docs/052). In C#, the JIT build beats the AOT exe on long runs (dynamic PGO).

## Invariants

- **Physics must stay byte-identical to the real game.** All 82 recorded solutions
  (`legacy/solution/`) must replay to Solved, and the physics digest (seeded random-walk
  fingerprint) must not change unless physics is meant to change. Rust reads
  `rust/tests-data/physics-digest.csv` if present, else C#'s `tests/.../Micro/physics-digest.csv`.
  Run the suite after any change to physics or search.
- **Search changes are pinned by node-count baselines**: `rust/tests-data/micro/micro-baseline.csv`
  (Rust) and `tests/.../Micro/micro-baseline.csv` (C#). Accept a deliberate change with
  `$env:UPDATE_BASELINE=1` and commit the CSV diff.
- **Rust golden files** (`rust/tests-data/golden/`) pin outputs that are not counts: heuristic
  values in every solution state, compact keys, window results, smoothed solutions, `info`,
  and `trace` hashes. `trace` is read by `transformer/fft` and `report/render-levels.py`;
  smoothed solutions get committed. Same workflow: `UPDATE_BASELINE=1`, review the diff,
  commit it. A golden diff nobody intended is a bug. `heuristics.txt`, `windows.txt`,
  `smooth.txt` and `trace.sha256` replay `legacy/solution`, so **promoting a shorter solution
  means regenerating those four** and committing them with the solution; a level's first
  promotion also raises the `old/` count in `ff-physics/tests/corpus.rs` (`Solutions::count`).
- Pruning/heuristics must stay admissible where optimality is claimed — the micro-level
  suite checks them against an independent full-state BFS in every reachable state.
- `levels/*.json` (and `levels/images.json`) is generated from the legacy Lua by the web
  loader (`scripts\export-levels.ps1`); don't hand-edit it. Hand-simplified levels
  and cut-outs (`<level>-simple.json`, `windoze-bonus.json`) are the exception: made by
  hand (`ffedit`), not by the export.
- A fixed `KnownBug` test going green means: delete that level's `known-bug:` entry.
- **Rust may diverge from the C# reference only deliberately.** A change that moves Rust's
  counts or outputs away from C# (shown by `ffsolve-rs bench --suite --compare
  rust/tests-data/csharp-bench-suite.csv`, C#'s counts at parity, or by a golden diff) gets a `solver/docs/` entry that says so. Both tools write
  `docs/ff1-results.csv` and `window-results.csv` in the same format under the same lock file.
  Keep that format compatible as long as C# still writes them.
- **Levels are referred to and ordered by their hall-of-fame number** (1–81,
  fillets.sourceforge.net/halloffame.php): the order of `docs/worldfame.lua`, the `number` column
  of the results. Keep new levels in `worldfame.lua` in that order.
