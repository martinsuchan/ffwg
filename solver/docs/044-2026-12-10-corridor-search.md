# 044 — Corridor search: A* only near the best known solution (2026-12-10)

## Idea

The hard levels (steel, ufo, hanoi, bathroom) end on memory long before A* proves the
optimum (docs/041, 042). Most of that memory goes into states where fish and items wander
through parts of the room that no good solution needs. `ffsolve-rs solve <level> --corridor`
tries the obvious shortcut: search only a **corridor** around the best known solution.

1. Replay the best known solution (`legacy/solution`, or `--corridor-from <file.lua>`) and
   record every cell a fish, or an item that moves at some point, ever occupies.
2. Grow that set by `--margin N` cells in all 8 directions (default 1), then fill its holes:
   every cell that cannot reach the grid's edge without crossing the set joins it.
3. **Freeze** items the solution never moves that lie wholly outside the region, but only if
   they are *supported* (see below): they become `item_fixed` (same index) and drop out of the
   state key.
4. **Keep** the region plus the level-file cells of every model that can still move, then
   close it downward (below). Every other cell that is free at the level-file positions
   becomes wall: one `item_fixed` model appended **last**, so every original model keeps its
   index and the solution's symbols mean the same.
5. Run the normal A* on the narrowed level, with all of `solve`'s options.

```
ffsolve-rs solve steel --corridor --no-record --memory max
ffsolve-rs solve steel --corridor --margin 0 --corridor-json steel-corridor.json
ffsolve-rs solve steel --corridor --corridor-from my-steel.lua
```

It prints one extra line before the search:

```
corridor   margin 1 from legacy/solution: kept 472/613 water cells, 17/23 items move, 3 frozen, +139 wall cells
```

Water = the cells not covered by an immovable model at the level-file positions that are
4-connected to a fish's start cells; "kept" = those in the kept set. "+C wall cells" counts
the new wall model's cells. `--corridor-json PATH` writes the corridor level (for `ffedit` or
a run of its own; its `sourceLevel` is the level).

## A restriction, never a change of physics

The first version walled off everything outside the region and froze every unmoved item
outside it. That let the corridor *change* the physics. steel at margin 1 "found" 167 moves,
below the level's proven A* bound of 176 (results.csv). At move 17 a heavy item fell onto a
new wall cell and stopped at y=10, where in the real room it falls on to y=14. At move 124 the
big fish's push was then blocked in the real room. The replay on the original caught it, but
the search had spent its effort on a room that does not exist.

Two rules now make the corridor a pure restriction:

- **Freezing needs support.** A candidate (unmoved, not a fish, not an `output_*` plug, no
  goal, wholly outside the region) is frozen only if some cell of it has, directly below
  (y+1), a cell of an immovable model of the level, the grid's bottom edge (the border), or a
  cell of another frozen item. This is computed as a fixed point. An item that rests on
  anything that can move, or on nothing, stays a normal item.
- **Downward closure.** Kept = the region (holes filled first) plus the level-file cells of
  every movable model that is not frozen. Then below every kept cell, the column stays kept
  down to the first cell of an immovable model or a frozen item (or the bottom). The new wall
  is every cell that is not kept and not occupied by any model at the level-file positions.

Why that holds: every cell a movable object can occupy in the corridor is kept. Moves cannot
enter walls, and a fall only goes down through kept cells, so it ends on an immovable model
or a frozen item, exactly where it ends in the level. A frozen item cannot fall in the level
either: it rests on something that never moves. So a move that is legal in the corridor has
the same outcome in the level. The corridor only blocks some moves: into the new wall, or a
push of a frozen item. Rerun with the rules: steel at margin 1 (60 s) reaches f=179 without a
solution, so no answer below the real bound appears.

## Why it is not a proof

The corridor's optimum is the shortest solution **inside the corridor**. A shorter solution
that leaves the corridor is not ruled out, so the result is never a lower bound for the
level, and `solve` says so: `shortest within the corridor (margin N) - no proof for the
level`. As a safety net, a corridor answer is still replayed on the original level:

- it replays on the original: `source     also solves '<level>'`, and `--out` writes it;
- it does not: `source     DOES NOT solve '<level>' (...)`, nothing is saved, exit code 1.
  With the rules above this should not happen; if it does, it is a bug.

Corridor runs never write `results.csv` (it records plain A* over the real level only,
docs/042). A shorter solution that replays on the original is promoted the usual way (smooth,
`solver/solutions` + `legacy/solution`, regenerate the golden files).

## The two traps

A Python prototype computed the region from `ffsolve trace` (one state per move). It missed
cells two ways, and the Rust implementation handles both exactly by observing **every
physics round**:

- **Falls.** `trace` records the state after a move has settled, so the cells an item falls
  through are never seen. Walled off, the item stops early, and the solution no longer
  replays. (The downward closure now keeps those cells anyway; the observer still decides
  which items count as moved and so which can be frozen.)
- **The load-time settle.** Items can start unsupported and fall while the level loads, before
  the first move (the pipe in `start`). Their level-file position and their fall are in no
  per-move state.

ff-physics got a round observer for this: the settle loop is generic over an
`FnMut(&Room)` called after every `begin_fall`. `settle_rounds` / `reset` pass a no-op closure,
which compiles to the old code (physics digest and all replay tests unchanged; `bench` on
steel, hanoi and start within noise). The public entry points are `Room::new_observed`
(observes the masked level-file positions, then each settle round) and
`Room::apply_move_observed` (no fast path, then each round).

**The guard.** `Corridor::build` (ff-search `corridor`) replays the solution on the corridor
and on the original side by side and compares every original model's x, y, out, lost and
alive after the load and after every move. Both must agree and end Solved, otherwise the build
fails with the move index. A failure means the region is wrong, not that the level is odd. The
test `ff-search/tests/corridor.rs` builds the corridor at margin 0 and 1 for all 81 levels
with a solution. Margin 0 is the tightest case, so it checks that the observer is complete:
with observation only at the end of each move (a mutation check), the guard fails on dozens
of levels and the micro level's fall column goes missing (measured on the first version,
before the downward closure).

The same test file checks the restriction rules on every level at margins 0 and 1, computed
independently of `Corridor::build`. Every kept cell that is not solid has a kept or solid cell
(or the grid's edge) below it, every frozen item is supported, every movable model's cells are
kept, and the wall is exactly the free cells outside the kept set. A micro level pins the
freezing rule. An unmoved item resting on a pushed item stays movable, and its column stays
open. Two items on the floor, one on top of the other and declared first, are both frozen.

## Results

Snapdragon X Elite, 32 GB, `ffsolve-rs` arm64, 12 threads, `--memory max` unless a time
limit is given. Logs in `solver/runs/20261210-*-reef-corridor*.log`.

| Level | Run | Kept water | Frozen | Reached | Stored | Time | Outcome |
|---|---|---|---|---|---|---|---|
| reef | plain A* (2026-12-09) | 409/409 | – | f=104 | 579 M | 706 s | memory limit |
| reef | corridor, margin 1 | 251/409 | 1 | f=152 | 531 M | 512 s | memory limit |
| reef | corridor, margin 0 | 196/409 | 1 | **f=169, solved** | 635 M | 678 s | 169 moves, replays on reef |
| steel | corridor, margin 0 | 401/613 | 6 | **f=185, solved** | 9 M | 7 s | 185 moves (= best known), replays on steel |
| steel | corridor, margin 1 | 472/613 | 3 | f=179 | – | 60 s limit | no solution yet (level bound 176) |
| ufo | corridor, margin 0 | 498/698 | 6 | **f=283, solved** | 122 M | 130 s | 283 moves (= best known), replays on ufo |
| music | corridor, margin 0 | 773/821 | 0 | **f=393, solved** | 369 M | 323 s | 393 moves (= best known), replays on music |
| hanoi | corridor, margin 0 | 824/963 | 1 | f=281 | 397 M | 453 s | memory limit (best 402, level bound 276) |
| bathroom | corridor, margin 0 | 210/767 | 13 | f=86 | 506 M | 569 s | memory limit (best 90, level bound 74) |

Plain-A* bounds for comparison (results.csv): steel 176, ufo 259, music 381, hanoi 276,
bathroom 74. Logs of the margin-0 series: `solver/runs/20261210-235004-*-corridor0-rust-max.log`.

- On reef the corridor moves the search far: with the same memory, plain A* stops at f=104
  and the margin-1 corridor at f=152. Growth near the end of the margin-1 run was ×1.07 per +1
  of f, so reaching 169 there would need roughly 3.3× the states (about 48 GB).
- The margin-0 corridor is searched completely: **within it, 169 is the shortest**, the same
  as the archive's solution. That is evidence, not proof, that reef's 169 is optimal: a
  shorter solution would have to leave the cells the known one uses.
- steel, ufo and music at margin 0 are searched completely too, and each corridor's
  shortest equals the best known solution (185, 283, 393). Five of five complete corridors
  confirm the known length; no shorter solution hides in the cells the known one uses.
- hanoi (growth ×1.03 per f) and bathroom (×1.26 per f, 4 short of 90) run out of memory
  inside the corridor. bathroom's corridor is tiny (210 of 767 water cells, 13 items
  frozen), yet its branching stays high.

## Open

- The downward closure keeps whole columns under the region, so some corridors are wider
  than the region suggests (steel margin 1: 472 instead of 455 water cells kept).
- `--corridor` with `--all` / `--levels-list` is not supported (exit 2).
