# 035 — windoze: windows across the hand-over, the bonus part as one move (2026-12-03)

`--symbols udlrUDLR` (docs/034) keeps the window optimiser out of the extra couple's
part, but also out of every window that spans a hand-over. So the hand-over stays where
the original put it: after move 162, with the normal fish exactly as they were. A shorter
windoze could hand over earlier or later, after other opening moves, with different
moves after it. Since the bonus part is already optimal on its own (164, docs/034),
moving the hand-over is the part that could still gain something.

## `WindowOptions.Block` / `improve --atomic S --atomic-touch P:T`

The bonus part is one atomic step, an `AtomicBlock`:

- **Token space.** The solution's one stretch of `S` moves (windoze: the 164 `wxyzWXYZ`)
  is written as one token (`#`). Windows, their lengths, the trajectory and the splices
  all work on that string, so a window can start before the block and end after it. The
  block counts as one move, and its length is fixed, so a shorter path in token space is
  shorter in full. Every solution handed out (`Improved`, the result) is written out in full.
- **Where it may start.** The token is one more move in the window search (move index
  `Symbols.Length`, inside the move byte). It is tried only where the target has the
  block played (its fish out) and the room does not yet. It starts only if some move of
  fish model `P` is blocked and leaves both `P` and model `T` touched. That is code.lua's
  `big:getTouchDir() ~= dir_no and bonuslevel:getTouchDir() ~= dir_no`. The windoze
  setting is `11:4`. All 164 moves must then play. `Room.ClearTouches()` (new; TouchDir is
  write-only for the physics) clears stale marks before each probe. The replayer applies
  the same test, so a splice that moves the hand-over is checked like any other.
- **The block's own symbols** are never moves on their own (excluded from `Allowed`). A
  window holding the token passes the `--symbols` filter.
- **Bound before the block:** +1 for the token. The block's fish and the items inside
  `T`'s box at the start (the bonus window's contents) claim nothing, because the block
  moves them as far as it likes. Every other fish and item still needs its own moves
  besides the token. After the block, and in windows without it, the bound is unchanged.
- **Reversal skip:** before the block, the turn kept only as a window's last move
  (`goalOnly`, docs/028) is kept as any other. The argument postpones that turn to the
  fish's next horizontal move. But the block's start depends on the big fish's facing,
  and a turn cannot be postponed past it.
- **Window ids** of windows that hold the token end in `|atomic`, since their length
  counts the block as one. All other ids equal `--symbols` ones, so a `--symbols` state
  file can seed an `--atomic` run.
- Not with `--deep` (the site climb refuses a block) or the ladder. No window-results.csv rows.

Window starts and ends in the log and the state file are token-space indices, so after
the hand-over they are 163 less than in the full solution.

## Tests

`WindowAtomicBlockTests`:

- compress and expand round-trip;
- the block starts at the original hand-over but not one big-fish step away;
- the bound is admissible from rooms before the hand-over to rooms after it;
- a detour wrapped around the hand-over is removed by `--atomic` but not by `--symbols`
  alone, and the result validates. The detour is one normal-fish move before the block
  and one after it, picked so that windows on either side cannot remove it.

Suite: 1314 passed. Micro baseline and physics digest unchanged.

## Run

`improve windoze --symbols udlrUDLR --atomic wxyzWXYZ --atomic-touch 11:4 --window 16
--grow 4 --grow-per-start --threads 6 --nodes 0 --window-seconds 600 --window-memory auto`.
It is seeded with the state of the `--symbols` run, which reached window 48 with nothing
found. The `--symbols` run was stopped, because this one covers all of its windows.

## Open

- A different bonus solution (another 164, or a longer one that leaves the window's
  contents better placed for part B) is not explored: the block is the original's.
- The pre-block bound ignores the bonus window's contents. A window over the hand-over
  that is long before it searches with a weaker bound than a plain one.
