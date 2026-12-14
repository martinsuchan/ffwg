# 047 — Rust memory pass (2026-12-12)

## Why

After docs/045–046 the long runs (`--memory max`) end on memory, not time: every unsolved
level that A\* can reach at all stops at 110 M – 640 M stored states (docs/042), at 27–134
bytes per state. A state held a docs/027 compact key (9–115 bytes: every mobile model's x, y
over the whole room plus 7 flag bits) and 17 bytes of node data and hash chain. This pass
asked how small a state can get without slowing the search. Up to 50 % of the speed was
allowed. In the end the serial suite lost ~5 %, and 12-thread runs got 4–9 % faster.

**Rule as in 045/046:** expanded / generated / stored / f and every solution stay identical
to C# (`micro_baseline`, `bench --suite --compare`, the physics digest, the 81 solutions,
golden files). Only the key bytes and the point where a memory-limited run stops change.

## Analysis (scratch `memstat`, 20 M expansions per level)

- **Positions:** a model can stand on fewer cells than its anchor box (the room grown by
  its shape) holds. The flood fill described below has corals' items at 178–403 places
  of ~1,150 box cells and the fish at 542–616. Over all mobile models the position bits
  shrink 75 → 61 (corals), 110 → 88 (society), 188 → 147 (music), 264 → 212 (steel) and
  420 → 365 (aztec): 13–22 %. Most of a key's saving comes from the flags and the layout
  table, not from here.
- **Flags:** of the 7 flag bits per model, items vary in none (plugs in 2), fish in 2
  (`is_left`, `alive`) plus `out` once gone. The other bits are constants of the model.
- **Layouts:** a search sees few distinct item layouts against many fish positions, from
  44 states per layout (alibaba) to 35,410 (labyrinth); society 321, aztec 10,453.
- **Store:** besides the key, a state held `next` 4, `parent` 4, `cost` 2, `estimate` 2,
  `move` 1, and 4–8 bytes of bucket slots.

## What changed

### 1. Compact key v2 (`position_table.rs`, `state_key_codec.rs`)

Per mobile model one bit field. In the room it holds `place << flag_bits | flag_code`;
gone (left the room, or a dead fish removed) it holds `gone_base + gone_code`.

- `place` is the index into the model's **position table**. The table is a flood fill
  over anchor positions from the settled start:
  - *fits*: no mark on a static cell (a model outside the key never moves); marks outside
    the room only for a model that leaves it;
  - *push rule* for items that neither swim nor leave: a step down is always possible; a
    step sideways or up only if some trailing-edge neighbour cell is not static (or lies
    outside the room). The reason: `get_resist` moves a model only from a pusher on such
    a cell.

  Identical-item classes share the union table, because the canonical sort may hand any
  member's position to any other. The codec panics on a place outside its table, so a
  wrong table cannot pass silently: the whole suite, the 81 solutions and every micro
  level run through it.
- **Flags:** per model, only the bits that vary are enumerated, through a 128-entry code
  table, separately in the room and gone. `busy` is always 0 (Rust never sets it). In the
  room `out` and `lost` are 0; gone means `lost`.
- Key sizes, docs/027 → v2 (`tests/state_key_codec.rs`): society 16 → 12 (reduced) and
  17 → 12 (all models), library 16 → 12 and 30 → 20, gems 115 → 102 and 141 → 126.
  `tests-data/golden/codec.csv` is regenerated.
- **`StateKeyCodec::legacy`** keeps docs/027's layout byte for byte. Its golden file is
  `codec-legacy.csv`, the old `codec.csv`, which equals C#'s keys. The **window
  optimiser** keeps it: window ids derive from the compact key and persist in `--state`
  files that C# shares, and its window memory limits stay as they were. (docs/049 later
  moved the window's own state table to the new key; the ids still use this one.)

### 2. Layout table (`layout_table.rs`, `solver_key.rs`)

The A\* store key is `[layout id u32 LE][fish bits]` (`SolverKey::Split`):

- The items' v2 bytes (an item-only codec, `StateKeyCodec::subset`) are interned in a
  `LayoutTable`: 64 mutex shards of linear-probing u32 slots, ids from an `AtomicU32`,
  records in 16,384-record chunks at stable addresses. `get(id)` reads without a lock, so
  phase-1 workers decode in parallel.
- Equal v2 keys ⇔ equal split keys, so the store tells exactly the same states apart.
- A fast move patches only the fish part (`patch_model`).
- Levels without fish or without items keep the whole key (`Plain`), and
  `FFSOLVE_PLAIN_KEY=1` forces it, for comparisons.
- Typical keys: 7–8 bytes (4 id + 3–4 fish) instead of 12–115. The table itself costs
  0.0–0.3 B/state (1.3 on cannons, which has few states per layout).

### 3. Leaner store (`state_store.rs`, `bucket_queue.rs`, `solver.rs`, `solver/parallel.rs`)

- **Estimate and move code leave the store** (`StateStore::lean`, −3 B/state). They ride
  in the queue entry instead: `Open { index u32, h u16, mv u8 }`, packed into 7 bytes, with
  `BucketQueue` generic over its item. A state updated after its first push (a cheaper
  path) gets its latest pair in a side map, flagged in a bitset (`Latest`). The stale
  test, pathmax and the reversal read that pair, so they see exactly what the store
  columns held, at the same moments (pipelined gather included). Under 2 % of states are
  ever updated: the map costs 0.1–0.4 B/state.
- **The path is rebuilt by replay.** For each state on the parent chain, it is restored
  from its stored key, and the first symbol in order whose child has the next state's key
  is taken. The reversal is skipped, from the move code just replayed. That is the stored
  move: of a parent's moves to one child, the first one tried sets it, and later ones tie
  and are dropped. A temporary assertion compared every replayed move with a stored move
  column across the full test suite and `solve --all` (serial, 12 threads, weight 3,
  `--partial-order sleep|pairwise`): no difference. One theoretical gap is sleep-set mode,
  where a same-cost update may store a later symbol from the same parent to the same
  child. The path would still be valid and as long; it was never seen.
- **Growth gate with a fill reserve.** The store now asks the gate for the new bucket array
  *plus* the bytes to fill it to load 0.75 (C# asks for the array alone).
  - Why: the leaner store let music double its buckets to 2^28 (+1.07 GB) at 134 M states
    under a 4 GB budget, with no room left to fill them. It stopped at 177 M states,
    below the 181 M of the step before.
  - Refused, the old table keeps filling past load 1, every byte holding a state.
  - The gate is asked again at twice the count, where the reserve is 0, as before.

## Result

**Long runs, `solve <level> --memory 4 --threads 12`** (stored states when the budget
stops the run; f15 = the end of docs/046, the C# key layout):

| level | 046 | + key v2 + layout table | + lean store + gate (047) | 047 vs 046 |
|---|---|---|---|---|
| society | 119.2 M (f=100) | 169.0 M (f=102) | 180.6 M (f=104) | **1.52x** |
| music | 94.7 M (f=326) | 181.1 M (f=361) | 207.0 M (f=364) | **2.19x** |
| steel | 75.4 M (f=152) | — | 176.0 M (f=162) | **2.34x** |
| aztec | 58.6 M (f=202) | — | 194.0 M (f=220) | **3.31x** |

At the limit that is 21–24 bytes per state, against 36–73 before.

**Bytes per state after 20 M expansions** (12 threads; store = key + link + parent + cost
[+ estimate + move]; total = the solver's `memory_bytes`, which includes buckets, queue,
layout table and side map):

| level | key 046 | store 046 | total 046 | key 047 | store 047 | buckets | queue | layouts | total 047 | ratio |
|---|---|---|---|---|---|---|---|---|---|---|
| society | 16 | 29.0 | 35.1 | 7 | 17.0 | 5.2 | 1.6 | 0.1 | 24.2 | 0.69x |
| music | 26 | 39.0 | 45.6 | 7 | 17.0 | 6.3 | 0.4 | 0.0 | 24.2 | 0.53x |
| steel | 35 | 48.0 | 54.3 | 7 | 17.0 | 5.5 | 1.4 | 0.1 | 24.1 | 0.44x |
| aztec | 55 | 68.0 | 74.0 | 8 | 18.0 | 4.9 | 1.9 | 0.0 | 25.0 | 0.34x |

**Speed.** Interleaved A/B against the end of docs/046, with the same counts throughout:

- **12 threads, 50 M expansions**, 3 rounds, median: society 16.4 → 15.8 s, music
  14.7 → 13.4 s. That is 4–9 % faster: less memory to touch in the serial merge.
- **Serial suite** (`bench --suite`, best of 3, k exp/s): about 5 % slower. The cost is
  the layout intern and the bigger queue entry.

| level | 046 | 047 | | B/state 046 | 047 |
|---|---|---|---|---|---|
| start | 1540 | 1444 | −6 % | 34 | 27 |
| wc | 1446 | 1342 | −7 % | 31 | 27 |
| cannons | 751 | 744 | −1 % | 48 | 27 |
| wreck | 1013 | 938 | −7 % | 30 | 24 |
| society | 680 | 644 | −5 % | 38 | 27 |
| library | 881 | 845 | −4 % | 37 | 26 |

- Long runs keep their rate per expansion, so they reach f 2–18 further in the same
  budget (table above). society at 4 GB takes 65 s instead of 33 s, but it expands
  1.5x the states.

## Deviation from C#

Counts, f, solutions and every output except the key bytes are as in C#. Two things differ
by design:

- Rust's A\* keys are its own (v2 + layout ids). They never leave the process. The window
  optimiser keeps C#'s keys (`legacy`), so `--state` files stay shared.
- A memory-limited run stores more states per GB and, with the fill reserve, refuses a
  bucket doubling C# would take. So it stops later, at a higher f, than C# under the same
  budget.

## What the unsolved levels need now

docs/042's estimates (from each level's growth per move, at the B/state of its last run),
rescaled by the B/state each level shows when a 4 GB budget stops it now (12 threads):

| level | stored at 4 GB | B/state then → now | need, docs/042 | need now |
|---|---|---|---|---|
| music | 207 M | 44.4 → 20.7 | ~24 GB | **~11 GB** |
| ufo | 207 M | 42.6 → 20.7 | ~38 GB | **~18.5 GB** |
| steel | 176 M | 54.1 → 24.4 | ~45 GB | **~20 GB** |
| computer | 202 M | 37.6 → 21.3 | ~74 GB | ~42 GB |
| labyrinth | 195 M | 26.6 → 22.0 | ~144 GB | ~119 GB |
| elevator1 | 193 M | 32.5 → 22.3 | ~290 GB | ~199 GB |
| elk | 194 M | 32.5 → 22.1 | ~517 GB | ~352 GB |
| hanoi | 192 M | 47.0 → 22.4 | ~877 GB | ~418 GB |

ufo and steel need a 32 GB machine. Music was tried at once:

- `solve music --memory max --threads 12` stopped on **commit** after 201 s, at 548 M
  stored states (21.8 B/state, ~11.5 GB). It raised the proven bound from 380 to **386**;
  the best known solution has 393 moves.
- The 2026-12-09 run stopped at 421 M states (44.4 B/state, 490 s, bound 380).
- At its growth (×1.0254 per move), reaching 393 needs about 1.19x more, ~650 M states or
  ~14 GB. That is just past what this laptop commits with its small pagefile.
- **Solved after a restart** (21 GB free, 22.5 GB commit): `solve music --memory max
  --threads 12` proved **393 optimal** in 327 s. It expanded 731 M states, stored 794 M,
  and used ~16.6 GB at 23.2 B/state. The archive's 393-move solution (Josef Peterka) is
  therefore the shortest possible. Music is the 17th proven level, the first one this
  pass brought into reach.

Right after it, the same command on ufo and steel (one after the other, in their own
window):

- **steel solved: 185 proven optimal** in 473 s, 564 M expanded and 612 M stored, at 24.8
  B/state (~14 GB). The archive's 185 (Josef Peterka) is optimal. docs/042 estimated ~45 GB
  at 54.1 B/state, which is ~790 M states; it took 22 % fewer. Steel is the 18th proven
  level.
- **ufo: bound 259 → 280** against a best known 283 (Gabor Braun). It stopped on free RAM
  after 460 s at 1.02 G stored states (22.0 B/state, ~21 GB). At ×1.0281 per move, the
  last 3 moves need about 1.09x more, ~1.11 G states or ~23 GB: a few GB more than this
  laptop leaves free.

Then other open levels, the same way (each stopped on free RAM or on the commit limit at ~21 GB):

| level | bound before → now | best known | stored | B/state | growth | to reach the best known |
|---|---|---|---|---|---|---|
| computer | 135 → **147** | 156 | 1.02 G | 22.3 | ×1.067 | ~38 GB, ~15 min |
| cellar | 313 → **325** | 375 | 1.01 G | 22.3 | ×1.091 | ~1.6 TB |
| bathroom | 74 → **76** | 90 | 0.84 G | 26.1 | ×1.570 | ~11 TB |
| hanoi | 276 → **305** | 402 | 0.95 G | 23.0 | ×1.029 | ~315 GB, ~1.9 h |
| corals | 138 → **142** | 242 | 0.97 G | 23.2 | ×1.140 | ~10 PB |
| elevator1 | 160 → **167** | 200 | 0.94 G | 23.8 | ×1.077 | ~243 GB, ~1.5 h |
| labyrinth | 222 → **238** | 278 | 0.97 G | 23.0 | ×1.036 | ~84 GB, ~31 min |
| cave | 134 → **138** | 186 | 0.95 G | 23.3 | ×1.206 | ~159 TB |
| reactor | 115 → **121** | 163 | 0.92 G | 23.7 | ×1.216 | ~73 TB |
| broom | 136 → **144** | 193 | 0.98 G | 22.7 | ×1.103 | ~2.5 TB |

Labyrinth now fits in 128 GB by its estimate (it was ~144 GB), and broom fell from ~6.4 TB
to ~2.5 TB.

The 16 levels proven before this pass ran again too (`solve <level> --memory max --threads
12`), so that results.csv holds this solver's time and memory for them. The merge keeps an
equal result as it is, so their rows were taken out of results.csv first, and the solver
wrote them again; the backup matched on every count. Expanded and stored are identical to
the 2026-12-09 check run (C#), so these times measure only the speed:

| level | stored | seconds 12-09 → 12-12 | B/state 12-09 → 12-12 |
|---|---|---|---|
| society | 517 M | 669.4 → 238.1 | 33.9 → 23.0 |
| rotate | 377 M | 462.5 → 130.0 | 34.8 → 23.1 |
| viking1 | 362 M | 430.4 → 151.3 | 39.1 → 23.4 |
| cabin1 | 86 M | 70.6 → 20.8 | 33.0 → 24.9 |
| duckie | 52 M | 53.4 → 15.0 | 35.0 → 24.0 |
| bathyscaph | 36 M | 29.2 → 9.0 | 40.9 → 27.3 |
| snowman | 29 M | 23.6 → 6.5 | 28.0 → 23.0 |
| stairs | 20 M | 16.0 → 5.0 | 32.0 → 24.4 |
| library | 5.1 M | 4.5 → 1.4 | 36.2 → 24.9 |
| gems | 0.90 M | 6.5 → 2.8 | 135.0 → 38.9 |
| wreck, cannons, start, wc, submarine, noground | ≤ 0.8 M | ≤ 0.7 → ≤ 0.2 | 30–48 → 24–27 |

About 3x faster and 30–40 % less memory on the large levels. Small tables keep a few
more bytes per state, because the fixed parts (position tables, the first bucket array)
weigh more there. Three runs took under 0.05 s and are recorded as 0.0 s, so results.xlsx
leaves their time blank (as it does for any run recorded at 0 s).

`report/` now shows 18 proven levels. Its `data.js` is regenerated from `results.csv` and
also picks up experiments 706 → 702 (deep window, 2026-12-11).

The docs/042 figure (~24 GB at 44.4 B/state, so ~540 M states) was low: music took 794 M
states. The other estimates above may be low by a similar factor (~1.5x).
Labyrinth gains least: its keys were already small (26.6 B/state). B/state falls a little
further at bigger budgets, because once the gate refuses a doubling the buckets cost less
per state.

## Open

- The rest of a state: `parent` 4 + `cost` 2 + `next` 4 + buckets ~3–6 + the key. The link
  could go with open addressing, but a table that cannot fill past load ~0.9 gives most of
  that back at the limit, where chaining fills on gracefully. Layout ids could be 3 bytes
  while under 2^24 layouts, but that needs a fallback (re-keying the store) for the rare
  level that crosses it.
- The stuck detector keeps its own per-layout cache. Keying it by layout id would save a
  layout write and compare per child.
