# ffsolve-rs: the Rust port of the solver

A 1:1 port of the C# solver (`solver/src`) to Rust, to measure whether Rust is faster than
.NET 11 at the same algorithm. Rules of the port: physics stays bit-identical
(`physics-digest.csv`, all 81 recorded solutions), search counts stay identical
(expanded/stored/f), and outputs that other tools read stay byte-identical. The C# tree
remains the reference and is never modified. The editor (`ffedit`) and harness (`ffgame`)
are not ported.

```
Cargo.toml            workspace (edition 2024, resolver 3); release = fat LTO, 1 CGU
rust-toolchain.toml   pins 1.100.1 + the 4 targets (rustup installs them on first use)
crates/ff-physics/    Level, Shape, ModelState, LevelData, LvlFormat, Corpus, Room, SolutionValidator
crates/ff-search/     A*, store, heuristics, stuck detection, window optimiser, solution diff/smoother
crates/ffsolve/       lib + bin `ffsolve-rs` (the CLI: every C# command, see below)
crates/ff-testkit/    shared test helpers (corpus, ;-CSV, libtest-mimic trials, micro levels, XorShift)
tests-data/micro/     the Rust suite's own micro-baseline.csv (node-count ratchet)
```

It reads the same data as the C# solver, in place: `solver/levels`, `solver/scenarios`,
`legacy/solution`, `solver/docs`, and the C# suite's `Micro/` CSVs and `.lvl` files.

## Build and test

```
scripts\build-solver-rs.ps1                      # this machine's target: build, tests, verify smoke
scripts\build-solver-rs.ps1 -Target win-x64      # x64 (tests run under emulation on ARM64)
scripts\build-solver-rs.ps1 -Target all          # + linux-x64/arm64 via cargo-zigbuild (glibc 2.28)
scripts\build-solver-rs.ps1 -KnownBugs           # only the known-bug (ignored) tests
cargo test --release                             # from solver/rust (cargo on PATH: ~/.cargo/bin)
```

Run cargo from inside `solver/rust`, so `rust-toolchain.toml` applies. Binaries land in
`target/<triple>/release/` (script) or `target/release/` (plain cargo). Linux cross-builds
need `winget install zig.zig` and `cargo install cargo-zigbuild`.

## ff-physics API (wave 1a)

| Rust | C# | Notes |
|---|---|---|
| `Dir`, `Weight`, `Action`, `GoalKind` | `Enums.cs` | `#[repr(u8)]`, same values; `Dir::x()/y()` -> `i32`; `Dir::from_u8`, `Weight::from_u8`; `GoalKind::name()` = C# member name |
| `Shape { mark_x, mark_y, w, h, bottom_x, bottom_y }` | `Shape` | `Box<[i8]>` marks in string order; `mark_count()`; `Shape::new(&str) -> Result` |
| `ModelState` | `ModelState` | `#[repr(C)]`, `Copy`, same fields/widths/order; `Default` = C# `default` |
| `ModelDef`, `UnitDef` | same | pub fields; `UnitDef.model: usize`, symbols are `char`; `UnitDef::symbols()` = `[up, down, left, right]` |
| `LevelJson`, `ModelJson`, `LevelLoader` | `LevelData.cs` | serde camelCase, case-sensitive, unknown fields ignored, missing = default |
| `Level { name, width, height, models, units, mutable_models }` | `Level` | `Level::build(&LevelJson) -> Result`; `border_index()`, `model_count()` (`usize`); fields pub, treat as immutable |
| `LvlFormat::{parse, load_file, error}`, `LvlFile` | `LvlFormat`, `LvlFile` | `headers: Vec<(String, String)>`; `header()`, `all()`, `expect()` |
| `Corpus`, `LevelPlace` | `Corpus` | `resolve(Option<&Path>, Option<&Path>)`, `resolve_from(.., starts)`; `try_read_*` -> `Option<String>`; `level_names()` -> `Result<&[String]>` |
| `Error`, `Result` | exceptions | `InvalidData` / `DirectoryNotFound` / `Io` / `Json`; `Display` = the C# message |

Decisions for the next waves:

- **`Room` holds `Arc<Level>`** (not `Room<'a>`): search creates many rooms per thread and
  shares one level across threads; `Arc` keeps `Room: Send + 'static` with no lifetime
  plumbing. `Level` is plain owned data (`Send + Sync`).
- Model indices are `usize` in `Level` (`units[i].model`, `mutable_models`,
  `border_index()`); the Room's grid stays `Vec<i16>` with `-1` = empty, as in C#.
- What C# exposed as `internal` (+ `InternalsVisibleTo`) becomes `pub` with `#[doc(hidden)]`
  where search or tests need it; white-box test hooks go behind a `test-hooks` feature.
- Fallible C# calls that throw return `Result`; `TryX(out ...)` returns `Option`.

## Room API (wave 1b)

`room/` has one submodule per C# partial file (`controls`, `fast_path`, `landslip`, `round`,
`rules`, `state`), each an `impl Room` block. C# `internal` items are `pub` + `#[doc(hidden)]`.

| Rust | C# |
|---|---|
| `Room::new(Arc<Level>) -> Result<Room>` | `new Room(level)` (throws on an occupied start cell / non-converging load settle) |
| `level()`, `level_arc()`, `model_count()`, `slot_count()` (border incl.) | `Level`, `ModelCount`, `SlotCount` |
| `state(i) -> &ModelState`, `models() -> &[ModelState]` (border last), `position(i) -> (x, y, is_left)` | `State(i)`, `Position(i)` |
| `get_model(x, y) -> i32` (`Room::EMPTY` = -1, border index outside), `field() -> &[i16]` (row-major, hidden) | `GetModel` |
| `apply_move(char) -> bool`, `settle_all()`, `reset()` | same |
| `is_solved()`, `is_solvable()`, `cannot_move()`, `is_fresh()`, `step_count()`, `last_dead_count()`, `last_impact()` | same |
| `use_fast_path()` / `set_use_fast_path(bool)`, `last_move_was_fast()`, `last_move_was_turn()` | `UseFastPath`, `LastMoveWas*` |
| `get_move_symbols(&mut [char]) -> usize`, `move_symbol_count()` | `GetMoveSymbols(span, out count)` |
| `state_key_size()`, `write_state_key(&mut [u8])`, `write_state_key_for(&mut [u8], &[usize])` | `WriteStateKey` (both overloads) |
| `restore_from_key(&[u8])`, `restore_from_key_for(&[u8], &[usize])` | `RestoreFromKey` |
| `restore_mobile(key: &[u8], &[usize])` | `RestoreMobile(ReadOnlySpan<byte>, int[])` |
| `save_mobile(&mut [ModelState], &[usize])`, `restore_mobile_from(&[ModelState], &[usize])` | `SaveMobile`, `RestoreMobile(ReadOnlySpan<ModelState>, int[])` |
| `capture() -> RoomSnapshot`, `capture_to(&mut RoomSnapshot)`, `restore_from(&RoomSnapshot)`, `RoomSnapshot::new(&Room)` | same |
| `would_disturb_with_fish_at`, `is_at_border` (`&mut self`: they mask/unmask), `clear_touches`, `set_busy`, `set_fast_falling` | same |
| `SolutionValidator::validate(&mut Room, &str) -> SolutionResult { solved, steps, failed_symbol, error }` | same |
| `scratch::{ResistArena, Frame, ModelCollector}` (hidden) | `Scratch.cs` |

Notes for the search port:

- Key layout (5 bytes per model, in the given model order): x i16 LE, y i16 LE, flags =
  `is_left | is_alive<<1 | is_out<<2 | is_lost<<3 | busy<<4 | (out_capacity & 3)<<5`.
- Model-set arguments are `&[usize]` (C# `int[]`); `Level::mutable_models` is the default set.
- Steady state does not allocate: `apply_move`, `restore_mobile*`, `save_mobile`, `capture_to`
  (`restore_mobile*` grows its scratch buffer once to the largest model set seen).
- Errors: only `Room::new` returns `Result`. Where C# throws later (settle cap of 1000 rounds,
  resist-arena overflow, `reset` on a bad level) Rust panics with the C# message; these are
  physics bugs. The CLI maps a panic to `error: <message>`, exit code 3 (C# catch-all).
- C# `ref struct` frames disposed by `using` are `Copy` tokens closed explicitly on every
  exit path (`arena.open()` / `arena.close(frame)`), in the same LIFO order; loops capture
  `end = arena.top()` first and index `start..end`, as C# captures `Items`.
- `get_unchecked` only in `mask`/`unmask`'s inside-the-room branch (C#'s `Unsafe.Add`).
- `SolutionValidator` counts `char`s where C# counts UTF-16 units (same for every symbol in use).

## ff-search API (wave 2a)

One module per C# file. Keys, hashes and heuristic values are byte-identical to
C# (every state of all reference solutions). Indices are `usize`, the store's
parent links `i32` (-1 = root), costs/estimates `u16`, queue items `u32`.

| Rust | C# | Notes |
|---|---|---|
| `bucket_queue::BucketQueue` | `BucketQueue` | `push(u32, i32)` (panics outside `0..2^24`), `try_pop() -> Option<(u32, i32)>`, `try_pop_from(f)`, `clear`, `memory_bytes` (C#'s figure) |
| `state_key_codec::StateKeyCodec` | `StateKeyCodec` | `new(&Level, &[usize])`, `encode(wide, compact)`, `decode`, `compact_size`, `wide_size`, `set_canonical` (docs/022 sorting), `has_symmetry` |
| `state_store::StateStore` | `StateStore` | `find_or_add[_hashed](key[, hash]) -> Result<(usize, bool), OutOfMemory>`; SoA chunks of 16,384; `parent/cost/estimate/move_code` + `set_*`; `hash(&[u8]) -> u32` (C#'s); `set_growth_gate(Option<GrowthGate>)`; `memory_bytes` |
| `state_set::StateSet`, `state_key_edit` | `StateSet`, `StateKeyEdit` | the older visited set (window optimiser) |
| `item_symmetry::ItemSymmetry` | `ItemSymmetry` | `classes(&Level, mobile) -> Vec<Vec<usize>>` (slot indices) |
| `memory_status::{MemoryStatus, MemorySample}`, `linux_memory` | same | `MemoryStatus::sample()`; `/proc` + cgroups on Linux |
| `memory_guard::{MemoryGuard, Lease, MemoryMode}` | `MemoryGuard` | `auto()/max()/fixed(bytes) -> Arc<MemoryGuard>` (+ `*_with` sampler/clock for tests), `register() -> Lease` (released on drop), `Lease::should_stop(bytes) -> Option<&str>`, `can_grow`, `growth_gate()`; `describe`, `gb` |
| `thread_clock::ThreadClock`, `growth_estimate::GrowthEstimate` | same | `now()` (thread CPU ticks); `from_marks(&[(f, expanded)])` |
| `relaxed_distance::RelaxedDistance` | `RelaxedDistance` | `to_exit`, `to_cell`, `plugs`, `at(x, y, is_left)`; `UNREACHABLE = i32::MAX / 4` |
| `exit_heuristic::ExitHeuristic` | `ExitHeuristic` | `new(&Level, &LevelReduction)`, `estimate(&Room)`, `item_bound` |
| `work_heuristic::WorkHeuristic` | `WorkHeuristic` | `build(&Level, &Room, walls, penalty)`, `estimate(&Room)` |
| `level_reduction::LevelReduction` | `LevelReduction` | `compute/safe/verified(&Arc<Level>, ..) -> Result`; pub `walls`, `mobile_models`, `frozen_models`; `throw_if_frozen_moved -> Result<(), String>` (C# message); `with_frozen` (hidden, tests) |
| `stuck_analysis::{StuckAnalysis, ShapeTables}` | `StuckAnalysis` | `mobile`, `mobile_with(.., &ShapeTables, fixed_solid) -> (mobile, solid)`, `fixed_solid`, `solid_cells`, `can_still_leave`, `fits`, `can_leave`; the per-level `ShapeTables` replace C#'s `ConditionalWeakTable`s |

## Solver API (wave 2b)

| Rust | C# | Notes |
|---|---|---|
| `stuck_detector::{StuckDetector, Probe, Verdict}` | `StuckDetector` | `Sync`; verdict cache = 64 `Mutex<HashMap<Box<[u8]>, Arc<Verdict>>>` shards (C# `ConcurrentDictionary`), dropped wholesale at 2^18 layouts or 256 MB (`trim_if_full`); `new_probe()` per thread (two-entry front); `layout_verdict -> Arc<Verdict>`, `evaluate(&Verdict, &Room, h, use_distances)`, `no_way_out`, `write_layout` |
| `solver::{Solver, SolveOptions, SolveResult, PartialOrderMode}` | `Solver` (+`.Parallel`) | `Solver::new(&Arc<Level>, Option<LevelReduction>) -> Result`; `solve(&SolveOptions) -> SolveResult`; `memory_bytes`, `growth`, `layers`, `stuck_pruned/raised/active/first_prune_at`; options and result fields as C# (`snake_case`, `SolveOptions::default()` = C# defaults, struct update for `with`) |

- **Counts are identical to C#** (expanded, generated, stored, f, answer), serial and
  parallel: `bench --suite --compare <C# --out file>` and the `micro_baseline_parity`
  test (every in-scope row of the C# `micro-baseline.csv`) check it.
- Parallel phase 1 runs on a rayon pool of `threads` threads built once per thread
  count; workers take runs of 16 batch slots from an `AtomicUsize` and write their
  slots' results through raw pointers (each slot is claimed once). Phase 2 merges
  serially. `--work` / `--partial-order` run serially, as in C#.
- `out of memory`: the store's fallible allocations end the search with C#'s status.
  A frozen model moving or a path over 65,535 moves panics with the C# message
  (C# throws `InvalidOperationException`); in a worker the panic reaches the caller.
- No `Observer` (live view). Test hooks (C# reflection): `room_mut`, `mobile`, `key`,
  `write_key`, `no_way_out`, `stuck_estimate` (`#[doc(hidden)]`).
- CLI: `solve <level>`, `solve --all | --levels-list` (one shared `MemoryGuard`),
  `reduce`, `bench --suite` (runtime line `Rust <rustc> release`). `--macro`,
  `--items`, `--layouts`, `--view*` exit 2. `bench --compare` also flags stored-count
  differences and ends with a verdict line.
- Shared test helpers for the micro suite: `ff-search/tests/common` (the in-scope
  `MicroVariants`, a per-binary result cache, `status_of`, corpus helpers).

## ffsolve helpers (reuse in later waves)

- `ffsolve::format`: `n0(i64)` (N0), `fixed(f64, d)` (F*d*), `number(f64, d)` (N*d*),
  `cs_bool` (`True`/`False`). Floats round half **away from zero** at exact ties, like .NET
  (Rust's `format!` rounds half to even), so CSV/report outputs can be byte-identical.
- `outln!` / `errln!` end lines with `cli::NEWLINE` (CRLF on Windows, like C#
  `Console.WriteLine`), so redirected output is byte-identical; `info` and `verify` are.
- `cli::{take_option, has_flag, int_option, parse_int, parse_long, parse_double, pad_left, pad_right}`
  with the C# `TakeOption`/`TryParse`/`{x,-n}` semantics; `parse_int_strict` (C# `int.Parse`,
  .NET's messages), `read_all_text` (`File.ReadAllText`: BOM stripped, .NET's not-found
  message), `read_saved_moves`, `solution_file_text` (the `.lua` format every command
  writes); commands return `cli::CommandResult` (`Err` = exit 3).
- `power_throttling::disable()` runs at startup (as C# Program.cs:29): EcoQoS off on Windows.
- `alloc::CountingAlloc` is the binary's global allocator (one thread-local add per
  allocation); `bench` reports its per-thread count where C# reads
  `GC.GetAllocatedBytesForCurrentThread()` (Rust: 0 bytes per move).
- C# `bench <level>` runs ~30 ms with the default 200 rounds, i.e. mostly tier-0 JIT code;
  compare with `--rounds 20000` too.

## Tests (ff-testkit)

Integration tests are `harness = false` binaries on libtest-mimic, one file per C# test
file, case names copied from MSTest (`Class::method::case`). Helpers in `ff_testkit`:
`corpus()` (resolved once), `repo_path()`, `micro_dir()`, `micro_levels_dir()`,
`lvl_files()`, `CsvTable` / `read_rows` (`;`-separated), and trial builders: `case`
(panicking body), `trial` (`Result<(), Failed>`), `ignorable` + `inconclusive(msg)`
(C# `Assert.Inconclusive`), `inconclusive_trial`, `known_bug` / `known_bug_if`
(`[TestCategory("KnownBug")]` = ignored trial, kind `KnownBug`, run with `-- --ignored`),
and `run(trials)`. `ff_testkit::micro` ports the reusable part of `MicroLevel.cs`:
`MicroLevel` (expect, tags, known_bugs + `known_bug(check)`, detour, lesson, traps
with `TrapOutcome`, json, `build()`), `micro_levels()` / `micro_level(name)` /
`micro_level_names()`, `scenario_levels()`, `load_dir`, plus `XorShift` (MicroFuzzer.cs)
and `fnv1a_utf16` (the digest test's walk seed).

## Micro suite (wave 2c)

`ff-search/tests/common/` holds the oracle and the checks, shared by the test binaries:
`reference_bfs` (full-state BFS, `for_level` caches per binary by name), `micro_checks`
(matrix, admissible, consistent, reduction, stuck, stuck-detector, stuck-estimate,
symmetry; `SolverProbe` over the solver's hidden hooks), `micro_fuzzer` (`generate`
draws the same rooms as C# for a seed/index), plus `matrix_rows` / `micro_rows` with the
`(none)` placeholder. One test file per C# file: `micro_tests`, `micro_baseline`,
`micro_fuzz`, `reversal_skip`, `scenario`, `stuck_detection`, `white_box`, `item_symmetry`.

- **Baseline:** `micro_baseline` ratchets against `tests-data/micro/micro-baseline.csv`
  (in-scope rows, seeded from the C# file; `UPDATE_BASELINE=1` rewrites only this file).
  `micro_baseline_parity` stays as the exact-equality check against the C# CSV.
- Not ported: `ExactRouter` / `Footprint` properties and the macro / items / layouts
  matrix columns (experimental solvers).
- Known bugs (`-- --ignored`): `Matrix_KnownBug::pairwise-unsound,astar-pairwise`
  (PO-PAIRWISE, fails as expected) and six `*_KnownBug::(none)` placeholders (pass).
- `Fuzz_Deep` is inconclusive without `FUZZ_COUNT` (`FUZZ_SEED`, `FUZZ_START`,
  `FUZZ_IDENTICAL`); findings are minimised into `%TEMP%\ffwg-fuzz\*.lvl`.

## Smoothing and diff API (phase 3-ii)

| Rust | C# | Notes |
|---|---|---|
| `solution_trace::{SolutionTrace, TraceKey, SolutionError}` | `SolutionTrace` (internal) | `new(&Arc<Level>) -> ff_physics::Result`; `solves(&str)`, `key() -> TraceKey` (`Box<[u8]>`, twin-canonical), `trace(&str) -> Result<Vec<TraceKey>, String>` (C# message), `room()/room_mut()` |
| `solution_diff::{SolutionDiff, DiffSite}` | `SolutionDiff`, `DiffSite` | `sites/diff(&Arc<Level>, current, reference) -> Result<_, SolutionError>`; `sites_of_keys/diff_keys<K: Eq + Hash>(&[K], &[K])` (C#'s overloads on traces); `DiffSite { start, end, ref_start, ref_end, closed }`, `length_delta() -> isize`; `common_states` (hidden) |
| `solution_smoother::{SolutionSmoother, SmoothResult}` | same | `new(&Arc<Level>) -> ff_physics::Result`; `smooth(&mut self, moves, Option<&str>) -> Result<SmoothResult, SolutionError>`; `switches(&str)`; `MAX_SEGMENT`, `MAX_SHIFT`; result fields as C# (`snake_case`, counts `usize`, `changed`) |

- `SolutionError::Argument { message, param }` is C#'s `ArgumentException`: `Display` gives
  .NET's `Message` (`... (Parameter 'reference')`), `param_name()` its `ParamName`
  (the CLI's `--deep` names the file at fault from it). `Physics` = `new Room` failed.
- Internal invariant breaks (smoothed result no longer solves, no DP path) panic with the
  C# message, as elsewhere.
- Parity: `solution_parity` (gated by `FF_SMOOTH_CS`, `FF_SMOOTH_RS` writes the Rust dump)
  compares trace checksums, diff sites and the smoother's exact move strings and counts
  (best vs original, best alone, original alone, original vs best) for all 81 levels.

## Window optimiser API (phase 3-i)

`window_optimizer` (+ private `search`, `shared`, pub `sites`) and `site_scheduler`, one
module per C# file. What `improve` / `ladder` (phase 4b) call:

| Rust | C# | Notes |
|---|---|---|
| `WindowOptimizer::new(Arc<Level>, Option<LevelReduction>)` | ctor | `None` = `LevelReduction::verified(level, moves)` per run (`compute` for `estimator`/`shortcut`) |
| `optimize(&str, &WindowOptions) -> Result<OptimizeResult, WindowError>` | `Optimize` | rounds, parallel windows; `optimize_with(moves, window, stride, node_limit, progress)` = the positional overload |
| `optimize_sites(&str, &WindowOptions, &SiteClimbOptions)` | `OptimizeSites` | `improve --deep`; `SiteClimbOptions::new(sites)` = C# defaults |
| `ladder(moves, &[i32] starts, window, grow, max_window, &WindowOptions, Option<LadderDoneFn>, store_pruned)` | `Ladder` | `Vec<LadderStart { start, fresh, incremental: Vec<LadderRung> }>` |
| `spread_order(count, seeds)`, `estimator(Option<&WindowOptions>)`, `shortcut(from, to, limit, options, node_limit)` | internal | the last two `#[doc(hidden)]` (tests) |
| `WindowOptions` | same | pub fields, `Default` = C# defaults, struct update for `with`; durations are `Option<Duration>`, `window_memory_limit: Option<i64>` |
| callbacks | delegates | `Arc<dyn Fn .. + Send + Sync>`: `TextFn` (progress, improved, log), `WindowDoneFn`, `KnownBarrenFn(&str) -> bool`, `WindowsFn(&str, &[String]) -> Vec<(i32, i32)>`, `SitesFn(&str) -> Vec<(i32, i32)>`, `ContainsBlockedFn(&[String]) -> BlockedTest` (`Box<dyn Fn(i32, i32) -> bool>`), `StartedFn(&SiteJob)`, `LadderDoneFn` |
| `OptimizeResult`, `WindowReport`, `LadderRung`, `WindowOutcome` (`name()`/`Display` = C# member name), `WindowHeuristic`, `WindowOrder`, `AtomicBlock` | same | indices, lengths, bounds `i32`, nodes `i64`, as C#; `saved()`, `length()`, `hit_limit()` |
| `site_scheduler::{SiteScheduler, SiteJob, SiteWindowStatus, SiteOutcome, SiteNext, SiteCounts}` | same | `try_next(&mut dyn FnMut(i32, i32) -> SiteWindowStatus) -> (SiteNext, Option<SiteJob>)`; `splice` returns `Err(msg)` where C# throws; `counts()` is a struct |

- Errors: `WindowError::{Argument, InvalidOperation}` with the C# messages (an invalid
  move string, an atomic block that does not occur exactly once, a bad token). Store
  out-of-memory and a frozen model moving panic, as in the solver. `optimize_sites`
  resumes a worker's panic after all workers stop (C# rethrows the first exception).
- Threads: scoped std threads on an atomic window counter (C#'s `Interlocked`), worker
  contexts pooled across rounds; `optimize_sites` uses `Mutex` + `Condvar` for C#'s
  `lock`/`Monitor`. Results are thread-count independent exactly where C# is.
- Move strings must be ASCII (byte index = move index); a non-ASCII block token is an
  `Argument` error (Rust-only; the CLI's token is `#`).
- Parity: `window_parity` replays 19 serial configurations (every heuristic, no reversal
  skip, no merge, node and memory limits, spread, stride, symbols, atomic block, window
  provider, site climb, both ladders) against `tests/data/window-csharp.txt`, written by a
  scratch C# console: every window's outcome, bound, nodes and stored states, and each
  result, match line for line.

## CLI (phase 4)

Every C# `ffsolve` command is ported, with the same options, defaults, console text
(CRLF line ends on Windows) and exit codes; `ffsolve-rs --help` is C#'s usage text minus
the dropped features. One module per command in `crates/ffsolve/src/commands/`.

| command | notes |
|---|---|
| `solve`, `solve --all \| --levels-list` | records into results.csv unless `--no-record` (plain A* only, solver/docs/042) |
| `improve <level>`, `improve <level> --deep` | window-results.csv rows exactly when C# writes them (plain: one per size unless `--no-window-record`, `--symbols`, `--atomic`; deep: one stride-0 row unless `--no-window-record`/`--no-record`); never results.csv. `--state` files and window ids are identical, so either tool resumes the other's |
| `ladder <level>` | `--log` CSV as C# |
| `smooth <level> \| --all` | `--write` writes legacy/solution (and solver/solutions where it holds the level), same `.lua` bytes |
| `trace <level>` | byte-identical JSON lines; random walks use `dotnet_random::DotNetRandom` (.NET's seeded `System.Random`, `Net5CompatSeedImpl`) |
| `results`, `reduce`, `verify`, `info`, `bench`, `bench --suite` | as before; `results --rebuild` writes no .xlsx |

- Not ported: `solve --macro/--items/--layouts/--view*` (exit 2), and the .xlsx views:
  a save of window-results.csv prints, once per process, `warning: window-results.xlsx not
  updated: run "ffsolve results --rebuild" (C#)` where C# rewrites the workbook silently.
- `improve` helpers: `deep_run::DeepRun` (blocked windows by their rooms, `--sites`
  parsing and mapping), `grow_policy::GrowPolicy` (`--grow-per-start`),
  `known_window::KnownWindow` (one `--state` line), all `pub` for the tests.
- Callbacks from the optimiser's workers share one `Mutex` (C#'s `logLock`), so console
  lines and the `--window-log`/`--state` files are written whole and in completion order.
- Parity (scratch dumps, not in the repo): `trace` on all 82 levels (default and
  `--distances --walks 1 --length 0`) plus walks and `--moves ""` on 10 levels are
  byte-identical (`trace_parity`, gated by `FF_TRACE_CS`); `smooth --all` and `ladder`
  print the same apart from timing; `improve` (plain, `--grow`, `--grow-per-start`,
  spread/walls/manhattan, `--no-merge`, `--symbols`, `--atomic`, memory limit, 4 threads,
  `--deep`) gives the same solution, window log, `--state` file and window-results.csv
  row apart from seconds.

## Quirks kept from C# (wave 1b, read this)

- Successor order is **unit order = model order**, not small-then-big: atlantis declares
  the big fish first, so its symbols are `UDLRudlr`.
- The border is the last model, FIXED, power None, `is_left = true`, at (-1,-1), shape `X`.
  `Room` arrays are sized `models.len()` (border included); loops over real models stop at
  `model_count()`.
- `Shape::w/h` count only `X` marks (trailing `.` ignored; an all-`.` shape is 0x0).
  `bottom_x/y` keep mark order.
- `ModelJson.x/y` are cast to `i16` truncating, like C# `(short)`.
- `ffsolve info` counts fish and weight-None models as "light" (the `default` branch).
- `.lvl`: a `#` continuation line containing a colon is read as a header; a repeated legend
  key yields two models; legend tokens split on spaces only.
- Corpus: index.json lists 82 levels; `levels/` also holds `windoze-bonus` and
  `hanoi-simple` (hand-made, `sourceLevel` set) plus `images.json`. The world map has 81
  entries: `ending` is `branch_setEnding`, not a node. 81 solutions in `legacy/solution`,
  13 originals in `old/`.
- Cargo 1.100 puts test executables under `target/.../build/<crate>/<hash>/out/`;
  `Corpus::resolve` walks up from there fine.
