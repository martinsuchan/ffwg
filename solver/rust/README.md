# ffsolve-rs: the Rust port of the solver

A 1:1 port of the C# solver (`solver/src`) to Rust, to measure whether Rust is faster than
.NET 11 at the same algorithm. Rules of the port: physics stays bit-identical
(`physics-digest.csv`, all 82 recorded solutions), search counts stay identical
(expanded/stored/f), and outputs that other tools read stay byte-identical. The editor
(`ffedit`) and harness (`ffgame`) are not ported.

Since the port met the 15 % bar (solver/docs/043), **this is the primary solver**. New work
happens here, and the C# tree is the frozen reference, matching this code at tag
`rust-parity`. Departing from C#'s counts or outputs is allowed, but only on purpose:
`bench --suite --compare tests-data/csharp-bench-suite.csv` shows it, the golden files
below are regenerated, and a `solver/docs/` entry says why.

```
Cargo.toml            workspace (edition 2024, resolver 3); release = fat LTO, 1 CGU
rust-toolchain.toml   pins 1.100.1 + the 4 targets (rustup installs them on first use)
crates/ff-physics/    Level, Shape, ModelState, LevelData, LvlFormat, Corpus, Room, SolutionValidator
crates/ff-search/     A*, store, heuristics, stuck detection, window optimiser, solution diff/smoother
crates/ffsolve/       lib + bin `ffsolve-rs` (the CLI: every C# command, see below)
crates/ff-testkit/    shared test helpers (corpus, ;-CSV, libtest-mimic trials, micro levels, XorShift)
tests-data/micro/     the Rust suite's own micro-baseline.csv (node-count ratchet)
tests-data/golden/    golden files: outputs the Rust suite pins (see "Golden files and baselines")
```

It reads the same data as the C# solver, in place: `solver/levels`, `solver/scenarios`,
`legacy/solution`, `solver/docs`, and the C# suite's `Micro/` `.lvl` files and
`physics-digest.csv` (until `tests-data/physics-digest.csv` exists, see below).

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

## Golden files and baselines

The suite pins its outputs in files under `tests-data/`, owned by Rust (no C# tooling
needed). Every check always runs and compares exactly; on a mismatch it prints the first
differing line with context. A deliberate change is accepted by regenerating:

```
$env:UPDATE_BASELINE = "1"; cargo test --release -p <crate> --test <name>; Remove-Item Env:UPDATE_BASELINE
git diff solver/rust/tests-data      # review: every changed line must be intended
```

then commit the diff with the change. A filtered run (`-- <filter>`) rewrites only the
blocks it ran. A golden diff nobody intended is a bug.

| file | pins | crate / test |
|---|---|---|
| `micro/micro-baseline.csv` | A* node counts on the micro levels and 6 corpus levels (a ratchet: fewer is fine, more fails) | `ff-search` / `micro_baseline` |
| `golden/heuristics.txt` | per level: reductions, distance tables, and along the best solution every heuristic value and stuck-analysis digest | `ff-search` / `heuristic_golden` |
| `golden/codec.csv`, `golden/codec-hashes.in` | compact keys (plain, canonical) and store hashes of 12 states per level; hash vectors | `ff-search` / `codec_golden` |
| `golden/windows.txt` | 19 window-optimiser runs: every window's outcome, bound, nodes, states; results, site climb, ladders | `ff-search` / `window_golden` |
| `golden/smooth.txt` | per solved level: trace checksums, diff sites, the smoother's exact move strings and counts | `ff-search` / `smooth_golden` |
| `golden/info.txt` | `ffsolve-rs info` of every level file (also read by `ff-physics` / `corpus`) | `ffsolve` / `info_golden` |
| `golden/trace.sha256` | SHA-256 of `ffsolve-rs trace` outputs (LF-folded): 4 variants, header lists the commands | `ffsolve` / `trace_golden` |
| `physics-digest.csv` | seeded random-walk digest of the physics, per level | `ff-physics` / `physics_digest` |

- The golden files started as the C# solver's dumps, byte-identical to Rust's output at
  the `rust-parity` tag (`info.txt` reordered to Rust's level order).
- `heuristics.txt`, `windows.txt` and `smooth.txt` replay `legacy/solution`: after
  promoting a shorter solution, regenerate them (`heuristic_golden`, `window_golden`,
  `smooth_golden`) and commit them with it.
- `physics-digest.csv` does not exist yet: the test reads the C# suite's
  `Micro/physics-digest.csv` (identical physics). `UPDATE_BASELINE=1` writes
  `tests-data/physics-digest.csv`, which is then read instead, so a deliberate physics
  change in Rust needs no C# edit (and gets a `solver/docs` entry: Rust diverges from C#).
- `crates/ffsolve/tests/data/dotnet-random.txt` is not golden: it pins .NET's
  `System.Random` algorithm and must never be regenerated from Rust.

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
| `new_observed(level, &mut dyn FnMut(&Room))`, `apply_move_observed(char, observe) -> bool` | Rust only: call `observe` after every physics round (load-time settle included; no fast path), for `corridor` (solver/docs/044) |
| `is_solved()`, `is_solvable()`, `cannot_move()`, `is_fresh()`, `step_count()`, `last_dead_count()`, `last_impact()` | same |
| `use_fast_path()` / `set_use_fast_path(bool)`, `last_move_was_fast()`, `last_move_was_turn()` | `UseFastPath`, `LastMoveWas*` |
| `get_move_symbols(&mut [char]) -> usize`, `move_symbol_count()` | `GetMoveSymbols(span, out count)` |
| `state_key_size()`, `write_state_key(&mut [u8])`, `write_state_key_for(&mut [u8], &[usize])` | `WriteStateKey` (both overloads) |
| `restore_from_key(&[u8])`, `restore_from_key_for(&[u8], &[usize])` | `RestoreFromKey` |
| `restore_mobile(key: &[u8], &[usize])` | `RestoreMobile(ReadOnlySpan<byte>, int[])` |
| `save_mobile(&mut [ModelState], &[usize])`, `restore_mobile_from(&[ModelState], &[usize])` | `SaveMobile`, `RestoreMobile(ReadOnlySpan<ModelState>, int[])` |
| `restore_fish_from(&[ModelState], &[usize], n)` | Rust only: undo a fast move (only fish `models[n]` changed), stepping it back on the grid (solver/docs/046) |
| `record_touches()` / `set_record_touches(bool)` | Rust only: whether a blocked move records `touch_dir` (default true, as C#). Nothing in a search key reads it, so the A* solvers and key-only window searches turn it off (solver/docs/046) |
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
- `get_unchecked` in `mask`/`unmask`'s inside-the-room branch (C#'s `Unsafe.Add`) and on
  the precomputed leading-edge offsets (`get_resist`, `is_on_pad`, `step_masked`,
  `is_inert_step`), each after a bounds test of the whole shape (solver/docs/045, 046).
- `SolutionValidator` counts `char`s where C# counts UTF-16 units (same for every symbol in use).

## ff-search API (wave 2a)

One module per C# file. Keys, hashes and heuristic values are byte-identical to
C# (every state of all reference solutions). Indices are `usize`, the store's
parent links `i32` (-1 = root), costs/estimates `u16`, queue items `u32`.

| Rust | C# | Notes |
|---|---|---|
| `bucket_queue::BucketQueue` | `BucketQueue` | `BucketQueue<T = u32>`: `new()` (u32 items) / `of()` (any `Copy` item; the A* solver queues a 7-byte `Open` with the estimate and move code, docs/047), `push(T, i32)` (panics outside `0..2^24`), `try_pop() -> Option<(T, i32)>`, `try_pop_from(f)`, `clear`, `memory_bytes` (C#'s figure for u32) |
| `position_table::position_tables` | — | Rust only (docs/047): per mobile model, the anchor cells it can ever occupy (flood fill over cells free of static walls, sideways/up pushes only where a trailing-edge neighbour is not a static wall), shared by identical-item classes; `PositionTable { code_of, place, count() }` |
| `state_key_codec::StateKeyCodec` | `StateKeyCodec` | `new(&Level, &[usize])` (Rust's compact key v2, docs/047: place index in the model's position table + only the flag bits that vary), `legacy(&Level, &[usize])` (docs/027's layout, C#'s bytes: the window optimiser's window ids, which persist in `--state`; its state table uses `SolverKey` since docs/049), `subset(level, models, mobile, wide_slot)` (a codec over some of the mobile models), `encode(wide, compact)`, `encode_models(&[ModelState], compact)` (same bytes, no wide key: the solvers' hot path), `patch_model(&[ModelState], n, compact) -> bool` (rewrite one model's field in a parent's key after a fast move; false for a model in a canonical class), `decode`, `compact_size`, `wide_size`, `set_canonical` (docs/022 sorting), `has_symmetry` |
| `state_store::StateStore` | `StateStore` | `find_or_add[_hashed](key[, hash]) -> Result<(usize, bool), OutOfMemory>`; SoA chunks of 16,384, the chain link and key interleaved in one record per state (one cache miss per chain step); `prefetch_bucket`/`prefetch_chain(hash)`; `parent/cost/estimate/move_code` + `set_*`; `lean(key_size)` drops the estimate and move columns (the A* solver, docs/047); `hash(&[u8]) -> u32` (C#'s); `set_growth_gate(Option<GrowthGate>)` (asked for the new bucket array plus room to fill it to load 0.75, docs/047); `memory_bytes` |
| `layout_table::LayoutTable` | — | Rust only (docs/047): interns item-layout byte strings as u32 ids, concurrently (`intern(&self, &[u8]) -> u32`, 64 mutex shards; `get(id)` lock-free, records in stable chunks), `memory_bytes`, `clear` |
| `solver_key::SolverKey` | — | Rust only (docs/047): the A* store key, and since docs/049 the window search's (one copy per `WindowSearch`, its layout table emptied per window; `layout_bytes()` charges the layouts to the window's memory limit). `Split`: `[layout id u32][fish bits]`, the item part interned in a `LayoutTable`; `Plain`: the whole compact key (no fish or no items, or `FFSOLVE_PLAIN_KEY=1`). Same API as the codec: `encode`, `encode_models`, `patch_model`, `decode`, `compact_size`, `set_canonical`, `clear`, `memory_bytes` |
| `state_set::StateSet`, `state_key_edit` | `StateSet`, `StateKeyEdit` | the older visited set (window optimiser) |
| `item_symmetry::ItemSymmetry` | `ItemSymmetry` | `classes(&Level, mobile) -> Vec<Vec<usize>>` (slot indices) |
| `memory_status::{MemoryStatus, MemorySample}`, `linux_memory` | same | `MemoryStatus::sample()`; `/proc` + cgroups on Linux |
| `memory_guard::{MemoryGuard, Lease, MemoryMode}` | `MemoryGuard` | `auto()/max()/fixed(bytes) -> Arc<MemoryGuard>` (+ `*_with` sampler/clock for tests), `register() -> Lease` (released on drop), `Lease::should_stop(bytes) -> Option<&str>`, `can_grow`, `growth_gate()`; `describe`, `gb` |
| `thread_clock::ThreadClock`, `growth_estimate::GrowthEstimate` | same | `now()` (thread CPU ticks); `from_marks(&[(f, expanded)])` |
| `relaxed_distance::RelaxedDistance` | `RelaxedDistance` | `to_exit`, `to_cell`, `plugs`, `at(x, y, is_left)`; `UNREACHABLE = i32::MAX / 4` |
| `exit_heuristic::ExitHeuristic` | `ExitHeuristic` | `new(&Level, &LevelReduction)`, `estimate(&Room)`, `item_bound` |
| `work_heuristic::WorkHeuristic` | `WorkHeuristic` | `build(&Level, &Room, walls, penalty)`, `estimate(&Room)` |
| `level_reduction::LevelReduction` | `LevelReduction` | `compute/safe/verified(&Arc<Level>, ..) -> Result`; pub `walls`, `mobile_models`, `frozen_models`; `throw_if_frozen_moved -> Result<(), String>` (C# message); `with_frozen` (hidden, tests) |
| `corridor::{Corridor, verify_replay, is_supported, model_cells}` | Rust only | `Corridor::build(&LevelJson, &Arc<Level>, moves, margin) -> Result<Corridor, String>`: the level narrowed around a solution, as a pure restriction (region, supported frozen items, downward-closed `kept`, appended wall, stats), guard included (solver/docs/044) |
| `layer_search::{solve, LayerOptions, LayerResult, Outcome}` | Rust only | `solve(&Arc<Level>, &LevelReduction, &LayerOptions { bound, .. }) -> Result<LayerResult>`: breadth-first search for a solution of at most `bound` moves (solver/docs/050, 051). `Solved` (a shortest one), `Exhausted` (none exists) or `Stopped`; `least_moves` is the lower bound it proved, `layers` the size of every layer. `number::StateNumber`: a state as one integer (layout id × fish positions, at most 56 bits; all levels but windoze fit). The exact visited set (`table`) is private |
| `tutorial::{Tutorial, BRIEFCASE, solve}` | Rust only | briefcase, whose script plays a part of the level (solver/docs/052): `Tutorial::of(level) -> Option`, `starts`, `play`, `allows(&mut Room, moves) -> bool`; `solve(&Arc<Level>, &LevelReduction, &Tutorial, &LayerOptions) -> Result<LayerResult>` |
| `stuck_analysis::{StuckAnalysis, ShapeTables}` | `StuckAnalysis` | `mobile`, `mobile_with(.., &ShapeTables, fixed_solid) -> (mobile, solid)`, `fixed_solid`, `solid_cells`, `can_still_leave`, `fits`, `can_leave`; the per-level `ShapeTables` replace C#'s `ConditionalWeakTable`s |

## Solver API (wave 2b)

| Rust | C# | Notes |
|---|---|---|
| `stuck_detector::{StuckDetector, Probe, Verdict}` | `StuckDetector` | `Sync`; verdict cache = 64 mutexed shards of two generations (C# `ConcurrentDictionary`, dropped wholesale), 256 MB in all; layouts not asked for lately go first (solver/docs/055; Rust only: the layer search allows more by the free memory, `set_cache_limit` and `trim`); `new_probe()` per thread (two-entry front); `layout_verdict -> Verdict` (`Open`, `Dead`, `Shared(u32)`: the number of a distance map that layouts share, `Own(Arc<[u16]>)` if there was no room to share it), `evaluate(&Verdict, &Room, h, use_distances)`, `no_way_out`, `write_layout` |
| `solver::{Solver, SolveOptions, SolveResult, PartialOrderMode}` | `Solver` (+`.Parallel`) | `Solver::new(&Arc<Level>, Option<LevelReduction>) -> Result`; `solve(&SolveOptions) -> SolveResult`; `memory_bytes`, `growth`, `layers`, `stuck_pruned/raised/active/first_prune_at`; options and result fields as C# (`snake_case`, `SolveOptions::default()` = C# defaults, struct update for `with`) |

- **Counts are identical to C#** (expanded, generated, stored, f, answer), serial and
  parallel: `bench --suite --compare <C# --out file>` checked it, and the
  `micro_baseline` ratchet (seeded from the C# CSV) pins it since.
- Parallel phase 1 runs on a rayon pool of `threads` threads built once per thread
  count; workers take runs of 16 batch slots from an `AtomicUsize` and write their
  slots' results through raw pointers (each slot is claimed once). Phase 2 merges
  serially, prefetching the store's buckets and chains a few children ahead. At weight 1
  with two or more threads, phase 1 of the next batch (gathered from the same bucket)
  runs while phase 2 merges the current one; stale entries are dropped in phase 2, so
  the merge order and counts do not depend on batch boundaries. Plain A* at weight 1 takes this batched loop on one thread
  too (the time limit is then checked per batch). `--work` / `--partial-order` and
  weighted serial runs use the serial loop, as in C# (solver/docs/045).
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
- Golden: `smooth_golden` pins trace checksums, diff sites and the smoother's exact move
  strings and counts (best vs original, best alone, original alone, original vs best) for
  all 81 levels (`tests-data/golden/smooth.txt`, C#'s dump at parity).

## Window optimiser API (phase 3-i)

`window_optimizer` (+ private `search`, `shared`, pub `sites`) and `site_scheduler`, one
module per C# file. What `improve` / `ladder` (phase 4b) call:

| Rust | C# | Notes |
|---|---|---|
| `WindowOptimizer::new(Arc<Level>, Option<LevelReduction>)` | ctor | `None` = `LevelReduction::verified(level, moves)` per run (`compute` for `estimator`/`shortcut`) |
| `optimize(&str, &WindowOptions) -> Result<OptimizeResult, WindowError>` | `Optimize` | rounds, parallel windows; `optimize_with(moves, window, stride, node_limit, progress)` = the positional overload |
| `optimize_sites(&str, &WindowOptions, &SiteClimbOptions)` | `OptimizeSites` | `improve --deep`; `SiteClimbOptions::new(sites)` = C# defaults |
| `optimize_own_length(&str, &WindowOptions, earlier)` | Rust only | `improve --own-length` (solver/docs/058); `earlier`: `KnownLength`s from a `--state` file. `WindowOptions::idle_limit` is for it alone |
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
- Golden: `window_golden` replays 19 serial configurations (every heuristic, no reversal
  skip, no merge, node and memory limits, spread, stride, symbols, atomic block, window
  provider, site climb, both ladders) against `tests-data/golden/windows.txt` (first
  written by a scratch C# console): every window's outcome, bound, nodes and stored
  states, and each result, match line for line.

## CLI (phase 4)

Every C# `ffsolve` command is ported, with the same options, defaults, console text
(CRLF line ends on Windows) and exit codes; `ffsolve-rs --help` is C#'s usage text minus
the dropped features. One module per command in `crates/ffsolve/src/commands/`.

| command | notes |
|---|---|
| `solve`, `solve --all \| --levels-list` | records into ff1-results.csv unless `--no-record` (solver/docs/042) |
| `solve <level> --layers [--bound N]` | Rust only: `layer_search` instead of A* (solver/docs/050). The default bound is one move less than the known solution; "no solution" then proves that one shortest and records it. Method `layers`; a stopped run is not recorded. `--table GB --forget`: a full table drops its oldest states (solver/docs/053). briefcase goes to `tutorial::solve`, and only this way (solver/docs/052) |
| `solve <level> --corridor` | Rust only: A* on the level narrowed to a corridor around the best known solution (`--margin N`, `--corridor-from FILE.lua`, `--corridor-json PATH`; ff-search `corridor`, solver/docs/044). Never recorded; the answer is replayed on the original; no optimality claim for the level |
| `improve <level>`, `improve <level> --deep` | window-results.csv rows exactly when C# writes them (plain: one per size unless `--no-window-record`, `--symbols`, `--atomic`; deep: one stride-0 row unless `--no-window-record`/`--no-record`); never ff1-results.csv. `--state` files and window ids are identical, so either tool resumes the other's |
| `improve <level> --own-length` | Rust only (solver/docs/058), with `--idle N`. Writes and reads the same `--state` files; no window-results.csv rows |
| `ladder <level>` | `--log` CSV as C# |
| `smooth <level> \| --all` | `--write` writes legacy/solution (and solver/solutions where it holds the level), same `.lua` bytes |
| `trace <level>` | byte-identical JSON lines; random walks use `dotnet_random::DotNetRandom` (.NET's seeded `System.Random`, `Net5CompatSeedImpl`) |
| `results`, `reduce`, `verify`, `info`, `bench`, `bench --suite` | as before; `results --rebuild` also rewrites both .xlsx workbooks |

- Not ported: `solve --macro/--items/--layouts/--view*` (exit 2).
- The .xlsx views (solver/docs/048): every save of ff1-results.csv or window-results.csv
  rewrites its workbook, as C# does (`sheet_writer`, `results_workbook`, the sheets in
  `window_results`). The XML parts are C#'s text; the zip is Rust's own (deflate by
  `miniz_oxide`), so the file's bytes differ from C#'s. A workbook open in Excel is a
  warning, never an error.
- `improve` helpers: `deep_run::DeepRun` (blocked windows by their rooms, `--sites`
  parsing and mapping), `grow_policy::GrowPolicy` (`--grow-per-start`),
  `known_window::KnownWindow` (one `--state` line), all `pub` for the tests.
- Callbacks from the optimiser's workers share one `Mutex` (C#'s `logLock`), so console
  lines and the `--window-log`/`--state` files are written whole and in completion order.
- Parity: `trace` on all 82 levels (default and `--distances --walks 1 --length 0`)
  plus walks and `--moves ""` on 10 levels was byte-identical to C# (now pinned by
  `trace_golden`, `tests-data/golden/trace.sha256`); `smooth --all` and `ladder`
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
  entries: `ending` is `branch_setEnding`, not a node. 82 solutions in `legacy/solution`,
  13 originals in `old/`.
- Cargo 1.100 puts test executables under `target/.../build/<crate>/<hash>/out/`;
  `Corpus::resolve` walks up from there fine.
