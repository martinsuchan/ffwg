# 042 — results: A* only, with time and memory estimates (2026-12-09)

## Why

- **Estimates.** For an unsolved level, `results.xlsx` showed how far the A* bound had
  got, but not what the rest would cost. With `--memory max`
  ([docs/041](041-2026-12-09-memory-limit.md)), the useful question is whether a level
  is within reach at all, and on how much RAM.
- **One table, one method.** `improve` wrote into `results.csv` as `method=window`
  whenever it shortened a solution, and that row then held a window run's counts
  instead of the A* run's. Twelve levels had lost their A* data this way. The window
  optimiser already keeps its own record (`window-results.csv`), so `results` is now
  plain A* only.

## What changed

- **Growth.** The solver marks (f, expansions) each time it first reaches a new f
  (`Solver.Layers`). From these, `GrowthEstimate.FromMarks` measures the factor per
  +1 of f near the end of the run. It goes from the last mark back to the nearest
  mark at most 1/8 of its count, so at least 3 doublings, and needs at least 4 moves
  of span. Otherwise the growth is 0, meaning unknown. It is measured only where f is
  a true bound (weight 1, no toll). The marks do not change any count, and serial and
  parallel runs mark the same layers.
- **`results.csv`** gained `growth` and `bytesPerState` (`Solver.MemoryBytes` per stored
  state). Both are recorded for unsolved A* runs and carried by `Merge` with the rest
  of the run. Older files load with both 0. `solve` prints the growth when it stops
  unsolved.
- **`results.xlsx`** replaced `seconds` with **`time`** and added **`memory`** (text). A
  solved level shows what A\* took: time, and stored × bytes per state. Both cells are
  green on a proven level, and memory is blank for runs before bytes per state was
  recorded. An equal result that measured its memory replaces one that did not
  (`Merge`). An unsolved level shows the estimate marked `~` (e.g. `~41 min`,
  `~59 GB`, `~> 100 years`, `~> 1 PB`). Both use `ratio = growth^(target − bound)`,
  where the target is the shortest known solution (hall of fame, bundled or ours). Memory is
  `stored × ratio × bytesPerState`, and time is `seconds × ratio`, which is a lower bound
  because the rate falls. `bound %` now uses the same target, so it includes `bundled`.
- **A* only.** `--macro`, `--items` and `--layouts` print `not recorded`. `improve` no
  longer writes to results. A deep `improve` run, which had been recorded nowhere but
  results, now writes one row to `window-results.csv` with stride 0: its largest
  window, the shortcuts and limits it hit, and note `deep`. The levels sheet keeps
  that row out of `covered` and `complete up to`.
- **Cleanup of the 12 `window` rows** in `results.csv`:
  - 8 (atlantis, corridor, floppy, grail, key, propulsion, redhat, turtle): restored
    to their best A* run from git history (`2fab0e0`/`8553ed4`).
  - 4 (hole, linux, map, barrel): no A* row in history, so they keep only their bound,
    status `bound from an earlier A* run`.

  The shorter solutions themselves are in `legacy/solution` (the `bundled` column) and
  in `window-results`.
- **steel** got its growth from the [docs/041](041-2026-12-09-memory-limit.md) log:
  1.1016 per move between f=144 and f=170, at 54.5 B/state. The estimate is 41 min and
  59 GB to reach 185.

## Check run

`solve <level> --memory max` was run on all 79 levels of `solve --all`, one at a time,
ordered by `bound %` descending. The point was to check the proven levels again and
to record growth for every unsolved one. The first 8 levels ran on a build without
the estimate columns, and the run was restarted from `society` on the final one.
Results are recorded in `results.csv` as they land.

It finished on 2026-12-09 at 22:55, after several interruptions. Claude Code's own
low-memory reaper killed it once, while `computer` ran with 2.9 GB free. From then on
it ran in its own PowerShell window. It was also paused once for `society`.

- **Proven levels:** all 14 solved again to the same proven optimum, mostly faster
  than their old record (cabin1 71 s vs 277 s, society 669 s vs 2049 s). Each now
  has its memory recorded, from 2 MB (wc) to 16 GB (society). society fits with
  1.3 GB to spare: in the first pass it stopped at 480 M of the 517 M states it
  needs, and only fitted after RAM was freed.
- **Newly proven:** `rotate` 213 (7.7 min, 12 GB) and `viking1` 119 (7.2 min,
  13 GB). In both, the hall-of-fame solution is optimal. That makes 16 proven.
- **Unsolved:** every other level stopped on memory, at 110 M to 640 M stored states
  (26.6 to 134 B/state). The last 12 levels stopped on commit rather than free RAM.
  The pagefile is small, so free commit (15.5 GB) ends up below free RAM (16.9 GB).
- **Within reach of a bigger machine:** music ~24 GB / ~11 min, ufo ~38 GB / ~21 min,
  steel ~45 GB / ~31 min, computer ~74 GB / ~46 min. Beyond these, labyrinth
  ~144 GB, elevator1 ~290 GB, elk ~517 GB and hanoi ~877 GB. All the rest are TB to
  "> 1 PB". briefcase and windoze are not part of `solve --all`, so they have no
  estimate.
- **`Merge` fixes from the run:**
  - A run with the same bound and a measured growth now replaces one without it.
  - A run with a lower bound fills in only `growth` and `bytesPerState`.

  Without these, the growth of computer, cellar, bathroom, cave and hanoi would have
  been dropped. Those five were filled in from their logs.

## Open

- The extrapolation assumes the growth stays constant. On levels far from the target
  (rush: bound 197 of 852) it only says "out of reach". On close ones it is worth
  checking against a run that actually gets there.
- The time estimate could model the falling rate. The runs now in the table would let
  us fit it.
