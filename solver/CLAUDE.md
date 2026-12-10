# solver/CLAUDE.md — the level solver

Loaded on demand when Claude touches files under `solver/`. Full command reference and
background: `solver/README.md`. Milestone log: `solver/docs/` (convention in
`solver/docs/README.md`; cite browser-port entries as "root `docs/NNN`" to stay unambiguous).

## What it is

A C#/.NET 11 console app (`ffsolve`) that finds or proves shortest solutions for Fish
Fillets levels: puzzle simulation only (move, push, fall, die, escape) plus search. No
rendering, Lua, audio or UI. Independent of `web/`; shares only the rules and level content.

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
docs/                      milestone log, hall of fame, results.csv, window-results.csv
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

Use the AOT exe for quick commands, but the **JIT build for long searches** (dynamic PGO is
~15-20% faster on multi-minute runs).

## Invariants

- **Physics must stay byte-identical to the real game.** All 81 recorded solutions
  (`legacy/solution/`) must replay to Solved, and `tests/.../Micro/physics-digest.csv`
  (seeded random-walk fingerprint) must not change unless physics is meant to change.
  Run the suite after any change to `Physics` or `Search`.
- **Search changes are pinned by `Micro/micro-baseline.csv`** (node counts). Accept a
  deliberate change with `$env:UPDATE_BASELINE=1` and commit the CSV diff.
- Pruning/heuristics must stay admissible where optimality is claimed — the micro-level
  suite checks them against an independent full-state BFS in every reachable state.
- `levels/*.json` (and `levels/images.json`) is generated from the legacy Lua by the web
  loader (`scripts\export-levels.ps1`); don't hand-edit it. Hand-simplified levels
  and cut-outs (`<level>-simple.json`, `windoze-bonus.json`) are the exception: made by
  hand (`ffedit`), not by the export.
- A fixed `KnownBug` test going green means: delete that level's `known-bug:` entry.
- **The Rust port must stay in lockstep with C#** for anything both have: same digest
  (it reads `Micro/physics-digest.csv` in place), same node counts (`ffsolve-rs bench --suite
  --compare <C# bench --out>` must say identical), byte-identical `trace`, CSVs and smoothed
  solutions. Its own ratchet is `rust/tests-data/micro/micro-baseline.csv`. A change to
  physics or search in one tree needs the same change in the other, or a deliberate
  decision to let them diverge (solver/docs/043).
