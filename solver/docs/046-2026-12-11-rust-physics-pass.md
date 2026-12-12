# 046 — Rust physics pass (2026-12-11)

## Why

After docs/045 the serial profile was dominated by physics: `begin_fall` 22 % of busy time,
then `restore_mobile_from`, mask/unmask and key encoding. This pass asked whether the room
could do less work per move: fewer passes, fewer branches, less undo and re-encoding. It did
not touch what a move does.

**Rule as in 045:** expanded / generated / stored / f and every output stay identical to C#
(`micro_baseline`, `bench --suite --compare tests-data/csharp-bench-suite.csv` at 1 and 12
threads, the physics digest, 81 solutions, golden files). No baseline or golden file changed.

## Result

Interleaved A/B (4 rounds, best / median k exp/s; same counts everywhere). `base` is the
binary before docs/045, `045` its end, `046` this pass:

| level | serial base | 045 | 046 | 046 vs 045 |
|---|---|---|---|---|
| start | 843 | 1064 | 1485 | 1.40x |
| wc | 856 | 1018 | 1395 | 1.37x |
| cannons | 359 | 431 | 728 | 1.69x |
| wreck | 537 | 691 | 966 | 1.40x |
| society | 332 | 421 | 659 | 1.57x |
| library | 433 | 541 | 839 | 1.55x |
| **geomean** | 1.00x | 1.24x | **1.85x** | **1.49x** |

- 12 threads: geomean base 1.00x, 045 1.99x, 046 **2.44x** (1.23x over 045; society 2737 →
  3641, wreck 3925 → 4878). Phase 2, the serial merge, now limits it, not physics.
- Physics alone (`bench <level> --rounds`, start/society/library/wreck): 045 1.10x, 046
  **1.74x** over base (1.58x over 045).
- Window optimiser, `improve library --window 56 --threads 1 --no-window-record`: 045 10.0 s,
  046 6.8 s (1.47x; base 11.9 s).
- Long run `solve society --memory 4 --threads 12` (~119M stored states, 90 s cooldown
  between runs, alternating order): wall time unchanged within noise. Every build from 045's
  end through f10, f11, f13 to the final one lands between 32.6 and 41.5 s, with no
  consistent order; heat dominates (without the cooldown, the first run of a pair wins by
  ~20 %). Process CPU time falls steadily: 045 ~265 s, f10 ~241 s, f11 ~223 s, 046 ~217 s
  (−18 %). That run is bound by phase 2 (the serial merge into a 4 GB store, DRAM latency),
  so cheaper physics frees cores but does not shorten it.
- Bytes per state unchanged in every suite row.

Measured with the 045 scratch tools (sampling profiler, interleaved A/B runner).

## What was kept (in order; serial suite gain over the step before)

| step | where | what | serial |
|---|---|---|---|
| **f1** | `landslip.rs`, `round.rs` | The fall fixpoint is a least fixpoint, so it is order-independent. After one full pass, rescan only the models that failed, and only while a model was stoned after the first failure of the pass before. A settled room ends after one pass, not two. `fallout` loops over the goal models only | +4.3 % |
| **f2** | `rules.rs`, `mod.rs` | `record_touches`: a blocked move's `touch_dir` (`set_touched`, a recursive walk) is read by no search key, so the A* solvers and key-only window searches turn it off. `touch_spec` runs only in rooms with an output plug (`has_plugs`) | +3.7 % |
| **f3** | `landslip.rs` | `fall_fixed: [bool]` indexed by model+1 (slot 0 = water) replaces the stoned set; `is_on_pad` reads the bottom-edge offsets and `fall_fixed` without bounds tests or branches on `EMPTY` | +4.0 % |
| **f4** | `fast_path.rs` | `is_inert_step` on the leading-edge offsets when the shape and the cell above stay inside the room (else the old loop); the goal test is shared | +4.4 % |
| **f6** | `rules.rs`, `mod.rs` | The seven balanced `unmask … mask` pairs of the rules recursions (`is_on_cond`, `collect_pads_into`, `collect_who_is_falling_into`, `collect_who_is_heavier_into`, `can_move_others`, `move_dir_brute`, `set_touched`) become `hide` / `unhide` on a `u64` mask that `get_resist` filters through (`is_resist`). Nothing is written to the grid. `touch_spec` keeps a real unmask (it reads the grid itself) | +4.7 % |
| **f7** | `rules.rs`, `fast_path.rs` | `step_masked(model, dir)`: a one-cell move rewrites only the trailing and leading edges instead of unmasking and masking the whole shape. One loop in `prepare_round` (`occupy_new_pos` steps; `free_old_pos` is gone). Sequential steps give the same grid as unmask-all/mask-all because the new places never overlap | +1.7 % |
| **f8** | `state_key_codec.rs` | `encode_models`' canonical sort buffer on the stack in tiers (32 / 256 / heap) | +3.6 % (canonical levels +6–9 %) |
| **f10** | `mod.rs`, `state.rs` | `is_solved` / `is_solvable` loop over precomputed lists (scored models, living goals); `reset_model_to_declared` copies a per-model template (`declared`) | +5.6 % |
| **f11** | `state_key_codec.rs`, `solver/parallel.rs` | Key patching: after a fast move (a fish turns or steps and nothing else changes) the child's key is the parent's with one bit field rewritten (`patch_model`, a 6-byte read-modify-write). Fish are never in a canonical class, so the patch matches `encode_models`; models in a class return false and take the full encoding | +10 % |
| **f12** | `window_optimizer/search.rs` | The same key patching for non-token fast children in the window search | window 7.2 → 6.55 s |
| **f13** | `state.rs`, `solver/parallel.rs` | Fish-only undo: after a fast move only one fish changed, so `restore_fish_from` steps it back with `step_masked` (or restores the mobile set if the delta is not one cell). An `Undo { Nothing, Fish(n), Mobile }` replaces the restore flag | +6.2 % |

Profile after f13 (serial society, share of busy time): `begin_fall` 19 %,
`expand_into_batch` 8 %, `find_or_add` 7 %, `verdict_for` 6 %, `restore_mobile` 5 %, merge 5 %,
`can_move_others` 4.7 %, `is_inert_step` 4.6 %, `step_masked` 4 %, `encode_models` 3.9 %.

## New tests

- `physics_digest.rs`, `Physics_RejectedMoveChangesNothing`: a seeded walk over all levels in
  lockstep, a plain room against one with `record_touches` off. A rejected move leaves models,
  step count, grid and freshness unchanged. After every move the grid equals one stamped from
  scratch (`restore_from`), which checks `hide`/`unhide` and `step_masked` together. After every
  fast move `restore_fish_from` gives back the models and grid from before. The walk must
  include at least one rejected and one fast move.
- `state_key_codec.rs` (tests): after every fast move of the round-trip walk, the patched
  parent key (plain and canonical) must equal `encode_models`.

## Deliberate deviations from C#

None in counts or outputs. In behaviour:

- The A* solvers and the window searches without a block test run with `record_touches` off,
  so `touch_dir` is not recorded on blocked moves there. Nothing they read depends on it; the
  `verify`, `trace`, `smooth` and harness paths keep it on.
- `restore_mobile*` and `restore_fish_from` declare the room fresh. As before, they expect a
  settled state (what a search keeps).

## Tried and dropped

| idea | measured | why dropped |
|---|---|---|
| **f5** skip the undo after a rejected move (the room is untouched, as the new test shows) | noise | rejected moves are rare in the expanded children |
| **f9** fall fixpoint bottom-up (models sorted by y, so one pass mostly suffices) | `is_on_pad` calls −29 %, time +4 % | the sort costs more than the saved probes |
| **f14** incremental support: before a round's moves, collect what moves plus the closure of what rests on it; the fixpoint looks only at those and treats every other model as stoned (with a test switch that checked it against the full fixpoint on every round of the digest walk) | suite 1.000x, physics +1.3–1.6 % | after f1 a settled room already ends after one cheap pass; not worth the extra state and its invariants (deaths, corpse removal, plugs and restores all reset it) |

## Open

- `begin_fall` is still the largest share (~19 % serial). What remains there is mostly
  `prepare_round` and `fall_model` over all models, every round; a dirty-model list would need
  the same invariants as f14 for a few percent.
- At 12 threads phase 2 (the merge into the store) now caps scaling, and on long runs it is
  all that counts (see Result). A sharded store / parallel merge is the next lever for those
  (docs/045 Open); more physics work will not shorten them.
