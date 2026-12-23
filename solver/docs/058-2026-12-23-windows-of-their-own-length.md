# 058 — `improve --own-length`: windows of their own length (2026-12-23)

The first item left open by [057](057-2026-12-23-improve-ff1-and-ff2.md). The uniform rounds grow one window
size for the whole solution, so a stretch that is cheap to search gets no longer windows than the dearest one.
That is how redhat's 283 → 279 was missed: it takes a window of 63 moves, and the rounds had ended at 56.

## What it does

`ffsolve-rs improve <level> --own-length` (`ff-search/src/window_optimizer/own_length.rs`, Rust only):

- **Each start finds its own length.** It begins at the usual length, goes a quarter longer after a window that
  holds nothing, and to 5/8 after one that takes too many nodes. It ends at a gain, at a limit above a length already
  ruled out, or after eight windows. Starts are a quarter of the usual length apart.
- **The nodes per window grow in passes.** The first budget is 20,000. A pass without a gain multiplies it by 2.5, up to
  `--nodes`. The shortcuts that save most together are spliced in at the end of a pass.
- **What was searched is known.** A window inside a ruled out one is skipped. One that hit the budget is searched
  again only with a larger one.
- **It may prove a solution shortest.** When one window covers the whole solution and holds nothing, the run ends.
- **The result does not depend on `--threads`.**
- **`--state` is shared** with the other rounds and with C#. A window stopped by its budget is written with that budget
  as its node limit. A resumed run goes on with the largest budget reached.
- **`--idle N`** goes on until N s bring no shorter solution, as in FF2.

## Measured

75 s on 3 threads, against `--window 16 --grow 4 --grow-per-start --nodes 200000`:

| Start | Uniform | Own length |
|---|---|---|
| redhat, 283 | 283 | **279** |
| redhat, the archive's 287 | 283 | 283 |
| barrel, the archive's 1237 | 1219 | 1219 |
| hole, the archive's 465 | **439** | 445 |

- **It is an addition, not a replacement.** On a solution nobody has worked on, the uniform rounds are as good or
  better: their small windows start at every fourth move. On one where they have ended, the new mode reaches farther.
- **A quarter longer each time, not half.** With half, the window that holds redhat's shortcut was jumped over: from 283,
  three settings with a quarter all found 279, four with half none.

## Four levels behind the record: map 1997 → 1995

`--idle 600 --nodes 0 --window-memory 1.5` on 10 threads, from the best known solutions:

| Level | Result | Largest finished pass, nodes per window |
|---|---|---|
| map | 1997 → **1995** | 312,500, usual length 34 |
| floppy | 944, no gain | 1,953,125, usual length 47 |
| atlantis | 570, no gain | 4,882,812, usual length 60 |
| linux | 650, no gain | 4,882,812, usual length 59 |

The gain is a window of 42 moves, [186..228], found after 20 s. Smoothed, `verify` and the web replay say Solved, promoted.

The rest of the New Generation branch and electromagnet ran the same way, without hanoi and rotate, which are proven. Nothing
got shorter:

| Level | Result | Largest finished pass, nodes per window |
|---|---|---|
| rush | 852, no gain | 4,882,812, usual length 78 |
| fdto | 243, no gain | 4,882,812, usual length 45 |
| nowall | 420, no gain | 781,250, usual length 36 |
| hole | 439, no gain | 4,882,812, usual length 51 |
| key | 522, no gain | 4,882,812, usual length 59 |
| keys | 281, no gain | 4,882,812, usual length 38 |
| redhat | 279, no gain | 4,882,812, usual length 53 |
| electromagnet | 458, no gain | 4,882,812, usual length 49 |

## Open

- `report/` still shows map at 1997 (and redhat at 283).
