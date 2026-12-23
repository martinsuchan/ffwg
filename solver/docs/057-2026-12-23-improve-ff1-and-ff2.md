# 057 — `improve` here and in FF2 compared; redhat 283 → 279 (2026-12-23)

The second game's `improve` (`ff2/rust/src/improve.rs`) works differently from this one. The question was
which is better, and what either could take from the other. Everything was measured with throwaway programs
outside the repository; both changed afterwards (see Open).

## How they differ

| | here | FF2 |
|---|---|---|
| Window length | one size for the whole solution, grown step by step | each start grows its own, as far as a budget of states reaches |
| Search in a window | exact, to the same room | the same, plus weighted searches, only the critters that moved, items kept near the known path |
| Items may end elsewhere | no | yes, if the rest of the solution still works (`straighten`) |
| When nothing is found | bigger windows | other ways of equal length (`drift`), a forced detour that is then repaired (`wander`) |
| Per window | time and memory limits, bounds logged | states only |

## Measured in FF2

- **Same start (solutions of the 2007 profile), same time, six rooms, 4,721 moves together.** After a minute on
  3 threads: everything 3,243, all kinds of windows 3,295, exact windows only 3,437, `straighten` only 3,549.
- **Where exact windows had nearly stalled,** 40 s more of them saved 6, 17 and 4 moves (rooms 54, 61, 99);
  everything together saved 60, 71 and 22.
- **`straighten` is the expensive part.** It looks at ever longer stretches even after several have used up their
  budget, and its failures are not remembered. Stopping a start after three such failures made a pass without
  a gain 2.3 to 2.5 times cheaper. Six rooms stood at 3,216 moves after 20 s instead of 3,611, and at 3,112
  instead of 3,127 at the end.

## Tried here

A prototype with FF2's ways on this game's physics:

- **Everything but the exact windows found nothing** on eight levels behind the hall of fame (atlantis, city,
  corals, floppy, linux, map, nowall, pavement; 50 s each). From the archive's hole and redhat, exact windows alone
  did better than everything together. The archive's solutions have no pushes left that nobody needs.
- **Windows of their own length found redhat 283 → 279.** The first gain is a window of 63 moves, [63..126]. The
  uniform rounds had ended at 56, because three windows there hit a limit (`window-results.csv`), although this
  stretch is cheap. `--grow 8 --grow-per-start` with 200,000 nodes, from window 40, missed it too: it has no window
  that holds this stretch and fits the limit.
- **The other 52 unproven levels** (all but windoze) gave nothing in 45 s each on 3 threads.

## redhat

279 moves, 4 below the 283 of the hall of fame. Smoothed (31 → 23 fish switches), `verify` and the web
replay say Solved, promoted. The tests that pinned redhat's difference from the archive as one stretch of −4 now
pin two of −4 each.

## Open

- **Here:** let every start choose its window's length by its cost, as FF2 does. Done in
  [058](058-2026-12-23-windows-of-their-own-length.md).
- **FF2:** the early stop in `straighten`, and remembering its failures. Done in
  [ff2/docs/016](../../ff2/docs/016-2026-12-23-improve-skips-what-failed.md).
- `report/` still shows redhat at 283.
