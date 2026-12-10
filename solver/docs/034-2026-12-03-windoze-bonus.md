# 034 — windoze's bonus window as its own level, and the output plug in the search (2026-12-03)

windoze can't be searched as a whole: its `code.lua` hands control between two fish
couples, and the search doesn't model that (docs/001, `IsScripted`). But the level
splits cleanly: moves 0–162 the normal fish, 163–326 the extra couple inside the bonus
window, 327–524 the normal fish again. The switch costs no move — it is the big fish's
blocked push against the window, which a recording never contains (root docs/088).

## `levels/windoze-bonus.json`

The bonus window cut out: a 19×13 room, the window's frame (`bonuslevel`, a light item
in windoze) as the wall, the extra couple, the five items inside and the output plug
`spuntik`, all shifted by (−23, −9). Goal: both fish out. Same move symbols (`WXYZwxyz`),
so an answer splices straight into windoze. No `sourceLevel`: replaying it on windoze
from the start means nothing. Moves 163–326 of windoze's own solution solve it (164).

Nothing outside the window touches it during 0–326 (the frame stays at (23,9)), so the
cut is exact for that phase. Moves 372–513 then push the frame with everything inside,
so a different end layout of the bonus could break the last part: a spliced answer has
to pass `verify` on windoze.

## The output plug in the search

The hole in the window's left wall holds the invisible `spuntik` (`output_left`): a
fish pushing left into it leaves the room (`Rules::touchSpec`), its capacity drops, and
after two fish it becomes a normal light item. Two things broke on windoze-bonus, where
it is the only way out:

- **The reduction froze it.** It never moves while it has capacity, so
  `StuckAnalysis.Mobile` called it scenery. Then its capacity was out of the state key
  and out of `RestoreMobile`: one branch's exits spent it for every other branch, and
  the search reported "no solution exists" after 22k states. Its cells were also wall,
  sealing the room. Now a plug with capacity left is always mobile.
- **The exit bound knew only the border** (`ExitHeuristic` → `RelaxedDistance.ToExit`),
  so the start was "unsolvable". A plug is FIXED while it has capacity, so it can only be
  used where the level declares it: those cells are now one more exit for a fish, one
  move (the push, facing that way) from an anchor whose push meets the plug and no wall.
  Admissible in windoze too, where the plug rides the window only once spent.

Tests: `OutputPlugHeuristicTests` (the plug never frozen in either level; the bound
never above the moves left along windoze's solution and its bonus part). Suite 1309
passed; micro baseline and physics digest unchanged (no other level has a plug).

## Result

`solve windoze-bonus`: **164 moves, provably shortest**, 34.7 M expanded in 31 s. The bundled bonus part is already optimal in the cut room, so a shorter
windoze has to come from the normal fish's parts (or from pushing the window around,
which the cut room can't express).

## `improve --symbols`: windoze without the bonus part

`WindowOptions.Symbols` (`improve --symbols S`): a window whose own moves use any other
symbol is skipped, and the window search expands only these symbols. On windoze,
`--symbols udlrUDLR` searches the normal fish's two parts and never a window over the
extra couple's part or across a hand-over, so every shortcut is one the game allows
(only the normal fish can move there anyway). The window ends keep their rooms, so the
big fish still stands against the bonus window at the hand-over. Test:
`WindowSymbolsTests` (windoze, window 12: no searched window overlaps 163–326, the
extra block survives unchanged, the result solves). Not with `--deep`.

## Open

- Windows across the hand-over, with the bonus part as one move: docs/035.

- The window optimiser's own exit bound still gives up on fish where a plug exists
  (`FishLeaveAnywhere`); it could use the plug cells the same way.
