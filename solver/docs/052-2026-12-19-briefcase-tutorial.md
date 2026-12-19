# 052 — briefcase: the tutorial counts

## Why

By the rules alone briefcase takes 219 moves, 6 fewer than Pavel Danihelka's record of 225.
Nobody can play them: the level's own script takes over on the way (docs/004). So the level
had no result at all. Martin asked how its shortest solution could be found.

## What the script does

`legacy/script/briefcase/code.lua`: once the small fish is at (25, 23) and the big one at
(27, 21), the script turns the big fish left and shows how the level is to be solved
(`demo_help.lua`). The player has no control meanwhile.

1. It makes 22 moves, `llllllllddLLLLLLLLLDLD`, and saves the game there.
2. Then it plays on, with restarts and loads of that save in between, and ends somewhere
   in the workshop.

In the original the player can press restart, which ends the show, and then load the save
(`LevelInput::specKey`, `Level::interruptShow`). That gives the position after step 1, with
its moves counted. The record was made that way: its moves 126-147 are these 22.

Undo does not get round it. After an undo the script runs once before the fish may move
(`m_locker->ensurePhases(1)` in `Level::own_initState`), and starts again.

## The rule

A step that puts the fish on those two places leads to where the tutorial saves, and costs
its moves too. Waiting for the end of the show gains nothing: from the save on it makes
moves that the player could make as well.

It is not enough to demand that a solution passes the place. They all do, the 219 moves too.
What costs the 6 moves is where the tutorial leaves the fish.

## Result

**225 moves, proven shortest.** No solution within 224 moves; 307 thousand states, 0.5 s.

| part | moves |
|---|---|
| to the place where it starts | 125 |
| the tutorial, up to its save | 22 |
| from there out | 78 |

A one-off search that refused that place altogether ran out after 322,384 states without a
solution, so there is no way round. It met the place in two ways only, after 125 and after
126 moves, with every item in the same cell. The two differ in how the big fish faces.

The browser port does not let the player interrupt the show (root docs/031), so there the
level takes the whole of it: 421 moves at least, by the same search with the end of the show
in place of the save.

All this is read from the scripts and the source of both versions. It was not tried in the
running game.

## What changed (Rust only)

- `ff-search/src/tutorial.rs`: the place and the moves, `Tutorial::allows` (may a player make
  these moves?), and a search of its own. A step onto the tutorial lands 23 layers on, which
  the layer search (docs/050) has no room for, and the level is small enough for a plain one:
  full states, both facings, only the fish's way out as an estimate.
- `solve briefcase --layers` uses it. Plain `solve`, `--corridor`, `--levels-list` and `improve`
  refuse the level, since their answers could not be played.
- `verify briefcase` says FAILED for a solution that ignores the tutorial.
- C# is unchanged and still finds the 219 moves.

## How it is checked

- `tests/tutorial.rs` reads the place and the 22 moves from the game's scripts and compares.
- The recorded 225 moves are allowed, the 219 are not, and nothing is found within 224.
- A small room where the way round a tutorial costs exactly two moves, with five tutorials,
  against a plain search that makes the tutorial's moves one by one.
- Without a tutorial it finds the optimum of every micro level.
- Three faults put in on purpose (tutorial moves not counted, the first turn left out, a
  shorter way to a known state ignored) each failed a test. The last one did so only after a
  case was added for it.
- Our own solution replays to *Solved* in Rust and in C#.

## Open

windoze, the other level with a script that plays along, still has no result of its own.

## Appendix: our solution

Smoothed, 5 fish switches. The moves up to the place differ from the record's.

```
drrrrrddddrrrrrrrrrrdrrrrrrrrdddrrrrddrrrDRDRRRRRRRRRRRRRDRRRRRRRRDDDRRRRDRRRRRRDDDDDDDDDDDLLLLLLLUULLUrrrlddddlddlddllllllllllllllllddLLLLLLLLLDLDddrrddddddrdrrrrrrrrrrrrrrrrrrrrrrrrrrDDDRRDDDDDDRDRDRRRRRRRRRRRRRRRRRRRURRRRR
```
