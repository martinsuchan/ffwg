# 045 — Rust performance pass (2026-12-11)

## Why

The Rust port (docs/043) is a 1:1 translation of C#, carrying only the low-level work C# already had
(docs/027). Now that Rust is the primary solver, this pass looked for Rust-specific speed and
memory gains, found by profiling and kept only when measured. The laptop now runs at full clock
(Snapdragon X Elite, 12 cores, 3.4 GHz; docs/029's 1.4 GHz battery cap is gone).

**Rule:** expanded / generated / stored / f and every output stay identical to C#
(`micro_baseline`, `bench --suite --compare tests-data/csharp-bench-suite.csv` at 1, 2, 4 and 12
threads, the physics digest, the 81 solutions, the golden files). No baseline or golden file
changed in this pass.

## Result

Interleaved A/B of the binary before this pass (`base`) against the final one, same counts
everywhere (k expanded/s, best of 4 rounds; median within 3 %):

| level | serial | 12 threads |
|---|---|---|
| start | 871 → 1081 (1.24x) | 2085 → 4488 (2.15x) |
| wc | 866 → 1032 (1.19x) | 1674 → 2354 (1.41x) |
| cannons | 374 → 439 (1.17x) | 1415 → 2419 (1.71x) |
| wreck | 571 → 708 (1.24x) | 1592 → 4139 (2.60x) |
| society | 347 → 441 (1.27x) | 1169 → 2964 (2.54x) |
| library | 456 → 560 (1.23x) | 1641 → 3030 (1.85x) |
| **geomean** | **1.22x** | **2.00x** |

At 4 threads the geomean is 1.57x.

- Long run, `solve society --memory 4 --threads 12` (two runs each): base 116.5 / 117.0 s,
  final 39.2 / 40.2 s (**2.9x**), both stopping at ~118.8M stored states (836k → ~2,450k exp/s).
  States per GB are unchanged (B/state identical in every suite row).
- Physics (`bench <level> --rounds`): geomean 1.10x (start 1.09x, society 1.12x, library
  1.06x, wreck 1.12x).
- Window optimiser, `improve <level> --threads 1 --no-window-record`: library `--window 56`
  11.9 → 9.5 s (1.25x), society `--window 34` 8.4 → 7.5 s (1.12x), same node counts.

## How it was measured

- **Profile:** a scratch sampling profiler (SuspendThread + GetThreadContext every 200 µs,
  symbols through dbghelp and the release PDB; WPR needs admin). Function, inlined-frame and
  line totals. The start profile (`solve society --threads 1 --nodes 3M`):

  | share of busy time | where |
  |---|---|
  | 16 % | `StateStore::find_or_add_hashed`: chain walk, two misses per link (`next` and keys in separate arrays) |
  | 14 % | `begin_fall` (compute_fall fixpoint 10 %) |
  | 13 % | `restore_mobile_from` + `restore_mobile` |
  | 8 % | `get_placed_resist`: every mark probed with a bounds test, for every direction |
  | 8 % | codec encode/decode + `write_state_key_for` (wide key as an intermediate) |
  | 8 % | mask/unmask |
  | 4.5 % | stuck `verdict_for` (layout, front compare, `Arc` inc/dec) |

  At 12 threads society ran at only ~3x serial: phase 2 (the serial merge) is 20–25 % of
  the work, and the workers sat in rayon waits.
- **A/B:** a scratch runner that runs two or more exe copies interleaved (A B A B ...),
  `bench --suite` serially and at 12 threads, `bench <level> --rounds` for physics; best and
  median k exp/s per level, the ratios and their geomean, and a check that every count matches.
  Noise: serial ~1–2 %, 12 threads up to ±8 % per level (measured A/A), long runs more
  (heat). A change was kept only if it won beyond noise on most levels and lost on none.

## What was kept (in order; each step's gain over the one before)

| step | where | serial | 12 threads |
|---|---|---|---|
| **S1** store record: chain link and key interleaved in one record per state (`[next u32][key]`, stride key+4), so a chain step is one miss | `state_store.rs` | +1–2 % | +5–11 % (wreck 1.11x) |
| **S2** phase-2 prefetch: hashes are known for the whole batch, so the bucket slot of child i+16 and the chain head record of child i+8 are prefetched (`prfm pldl1keep` / `_mm_prefetch`) | `state_store.rs`, `solver/parallel.rs` | — | geomean 1.14–1.17x (society 1.21x, library 1.32x) |
| **S2b** plain A* at weight 1 takes the batched loop on one thread too (phase 1 inline, no pool), so the serial merge gets the same prefetch | `solver.rs` | geomean 1.145x (society, library ~1.20x) | — |
| **S3** pipelining: while the calling thread merges batch k, the pool simulates batch k+1, gathered from what the bucket held before batch k's children came in. Stale entries are now dropped in phase 2, when the merge reaches them (the serial loop's moment), so counts do not depend on batch boundaries. Phase 1 keeps all workers (leaving a core to phase 2: 4 threads 0.95x, against 1.16x with all) | `solver/parallel.rs` | — | 1.15–1.26x (start 1.53x, wreck 1.33x); 4 threads 1.16x |
| **S6** `VerdictHandle` instead of `Arc<Verdict>`: the two shared verdicts (open, dead) are statics, so the hot path no longer bounces one `Arc` refcount between 12 cores | `stuck_detector.rs` | — | geomean 1.32–1.38x (wreck 1.61x, society 1.45x, library 1.03x) |
| **S4a** `get_resist` in the room: per model and direction, the precomputed offsets of the leading-edge marks (the ones whose neighbour that way is not a mark), no bounds tests; the `is_on_pad` bottom-edge argument, generalised. Frame order unchanged | `room/mod.rs` | +4.5 % | |
| **S4b** `restore_mobile_from`: a `u64` bitmask of moved models (≤ 64, else the old path) | `room/state.rs` | +2 % | |
| **S5** `StateKeyCodec::encode_models`: the compact key straight from `&[ModelState]`, no 5-byte wide key in between (A* children, window-search children). Equivalence checked on every corpus, micro and scenario level in `state_key_codec` | `state_key_codec.rs`, `model_state.rs` | +3.7 % | |
| **W1** window search: `item_bound` clamps goals once when the goal is set (twins share their marks, so their clamp) and stops at the first twin that cannot raise the maximum. Exact, same h | `window_optimizer/search.rs`, `shared.rs` | `improve library --window 56`: 1.16x | |

Memory per state is unchanged (S1 only rearranges the same bytes; `memory_bytes` unchanged).

## Deliberate deviations from C#

None in counts or outputs. In behaviour:

- Serial plain A* (weight 1, no `--work`, no `--partial-order`) runs the batched loop, so the
  `--seconds` limit is checked per batch of up to 2048 expansions, not per expansion.
- Phase 2 makes the stale test (C# makes it at gather and again in phase 2; the results
  differ only for a node made stale and then fresh again in between, which C# would drop).
  The suite matches C# at 1/2/4/12 threads.
- `VerdictHandle` replaces `Arc<Verdict>` in the stuck detector's API.

## Tried and dropped

| idea | measured | why dropped |
|---|---|---|
| **PGO** (llvm-tools, `-Cprofile-generate`) | — | rustc crashes (STATUS_ACCESS_VIOLATION) instrumenting ff-search on aarch64-pc-windows-msvc; with `-Cllvm-args=-disable-vp=true` it builds, but the written `.profraw` is rejected by `llvm-profdata` ("symbol name is empty"), also without LTO and name compression. Toolchain problem; retry with a newer Rust |
| **mimalloc** as global allocator | serial +3 %, 12 threads +4–5 % | the long run (`solve society --memory 4 --threads 12`) stored 104.4M states vs 118.9M (−12 %): its overhead on the big chunk allocations counts against the memory limit. A hybrid (mimalloc only below 64 KB) still −3 % states. States per GB matter more for long runs |
| bucket load factor 2 | −10 % B/state (society 37.9 → 34.2), +7 % states in the long run | suite −4 %, long run 48–64 s instead of 35–37 s; not worth it at the default. Could return as an option if memory, not time, is the limit |
| packing parent/cost/estimate/move into 8 B | (analysis) | only −1 B/state and caps cost at 4095 |
| prefetch 32/16 and 8/4 children ahead, prefetch of the second chain link, prefetch of the next popped node | 0.95x, −3–4 %, ±0 | 16/8 is the sweet spot |
| batch sizes 1024–8192 | noise | 2048 kept |
| `compute_fall` skipping fixed walls; `restore_mobile` bitmask | ±0 | no gain |

## Open

- Phase 1 scales poorly from 8 to 12 threads (society at 12M nodes: 4.1 s → 3.5–3.9 s);
  with S3 phase 1 and phase 2 now take about the same time, so the next lever is either
  cheaper physics (`begin_fall` is 22 % of serial busy time) or a parallel phase 2
  (sharded store), which would change the merge order only if done carelessly.
- PGO once the toolchain stops crashing.
- Serial profile now: `begin_fall` 22 %, `expand_into_batch` 13 %, `restore_mobile_from`
  6.7 %, unmask 5.8 %, `verdict_for` 4.4 %, mask 4.3 %, `find_or_add` 4.3 %.
