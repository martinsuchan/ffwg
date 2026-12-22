# 011 - The Den in 127 moves; three more rooms proven by layers

**Date:** 2026-12-22

**Three more rooms are proven, all as long as the record.** That makes 64, one of them a bonus room. The Den went
from 248 moves to 127.

| Room | Before | Now | Record | States | Time | Memory |
|---|---|---|---|---|---|---|
| SCUBA-Diving Dentists (20) | 244, at least 174 | 244, proven | 244 | 1.93 billion | 140 s | 9.5 GB |
| Dumped Snowmen (47) | 233, at least 152 | **232, proven** | 232 | 3.95 billion | 17 min | 10.4 GB |
| The Den (102) | 248, at least 87 | **127, proven** | 127 | 7.41 billion | 50 min | 14.5 GB |

- **How they were chosen.** For each open room, the states of its last A* search were multiplied by
  `growth^(record - bound)`. These three came out lowest, at 29, 30 and 84 billion.
- **The estimates were 15, 8 and 11 times too high.** The number of states grows more slowly the further a
  search gets: by 1.056 per move at the end of A* in room 20, by 1.024 at the end of the layers.
- **The length of the record is worth asking for**, even where ours is far longer. `solve 102 --layers
  --max-moves 127 --forget --memory 15` found in 50 minutes what shortening our own solution never would: doc 006
  guessed that the record solves the room in another way.
- **A solution takes longer than a proof.** The first pass met the goal after 8 minutes in room 47 and 24 in 102.
  The rest of the time went into further searches for the moves themselves, so a time limit that is
  enough for a proof can be too short for a solution.
- **All three solutions were replayed in the game's own code** (see [010](010-2026-12-22-audit.md)): the same
  state after every move, and all rooms solved. Only the falling marks of objects that had already left
  The Den differ, and those have no effect.

As in 010, "proven" in a room with a crab or a snail, here 47 and 102, leaves out ways through a wall.

Over the 109 rooms with all stars our solutions take 32,924 moves now, against 24,467 for the records.

## Open

The next rooms need far more. The estimate goes up to the length of the record:

| Room | Ours | Record | At least | Estimate |
|---|---|---|---|---|
| Veterans of the Great War (28) | 317 | 298 | 174 | 330 billion |
| Three Pack (70) | 89 | 89 | 70 | 50 to 110 billion |
| Heavy Lifters (101) | 276 | 264 | 127 | 630 billion |

Against that, 7 billion just fitted into 15 GB. These rooms need a better bound first.

### Three Pack (70): at least 70, not 62

Is 89 the shortest there? That asks for a search within 88 moves. Shorter ones show how far that is:

| Within | 48 | 51 | 54 | 57 | 60 | 69 |
|---|---|---|---|---|---|---|
| States, million | 39 | 78 | 178 | 322 | 658 | 3,451 |

No solution within 69 moves, after 478 s and 13 GB. Up to 60 the states grow by 1.27 per move, from there to 69 by 1.20.
At 1.15 to 1.20 for the rest, 88 moves take 50 to 110 billion states.

The bound is exact along the last 26 moves of our solution, and says 28 for the whole 89 at the start. It knows only
the ways of the two fish to the exit. What it misses is that a heavy item bars the big fish's way. The fish has to push
it aside through a gap one cell high, with a row of other items, and most moves go into making that row.
