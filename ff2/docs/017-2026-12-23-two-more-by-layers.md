# 017 - Black Powder and Veterans of the Great War proven; how to climb by layers

**Date:** 2026-12-23

**Black Powder (29) is proven: 177 moves with all four stars is the shortest, as long as the record.** It took 12.8
billion states, 28 minutes and 18 GB, the largest proof of a room so far.

**Veterans of the Great War (28) went from 311 moves to 298, as long as the record, and that is proven too**: 4.9 billion
states, 19 minutes, 18 GB. The search was made within the length of the record, as for The Den in
[011](011-2026-12-22-three-more-by-layers.md).

Two more rooms got higher bounds.

| Room | Ours | Record | At least, before | Now | States | Time |
|---|---|---|---|---|---|---|
| Black Powder (29) | 177 | 177 | 101 | **177, proven** | 12.8 billion | 28 min |
| Veterans of the Great War (28) | 311, now 298 | 298 | 174 | **298, proven** | 4.9 billion | 19 min |
| Heavy Weapons (68) | 194 | 194 | 128 | 169 | 8.9 billion | 25 min |
| Pipefitting (23) | 202 | 194 | 111 | 157 | 15.2 billion | 28 min |

## Which room can be proven

A* had looked hopeless for all three: by the growth at its end, the results table guessed 77 TB for room 29. Searches by
layers within a few growing lengths say much more, because they show how fast the growth falls:

| Within, room 29 | 119 | 123 | 127 | 131 | 176 |
|---|---|---|---|---|---|
| States, billion | 1.78 | 2.25 | 2.76 | 3.32 | 12.83 |
| More than the one before | | 26 % | 23 % | 20 % | |

Carried on to 176 moves this trend gave 10 to 20 billion. The table's own estimate, with the growth held fixed, still said
324 GB at a bound of 132.

In the other two the growth hardly falls: 34 to 37 % per four moves in room 23, 33 to 34 % in room 68. Roughly, 68 needs
40 to 50 billion states and 23 more than 100 billion.

## Memory and steps

- **`--memory max` in a window of its own.** Room 29 needed 18 GB, more than `auto` would have allowed. A background job
  of Claude Code with a limit of 17 GB was stopped by Claude Code itself when memory ran low. A guessed limit of 12 GB cut rooms 23
  and 68 short.
- **`scripts\prove-ff2.ps1`** does this: it waits for other searches, keeps the PC awake, tries the lengths of a room in
  the order given and skips those already ruled out.
- **Steps of four moves are too small.** Every search starts from nothing, and the longer one contains the shorter. Steps
  that double the states, here about nine moves, cost at most as much again as the last one. Halving the interval is no
  better: a search that runs out of memory costs much and says nothing.

## The other two with all the memory

**Heavy Weapons (68) within 193 moves**, tried in full with `--memory max`: stopped after 31 minutes, 10.1 billion states and 22 GB, at move 118 of 193. So the
bound stays 169. The limit it met was `commit`, what Windows lets all programs reserve (RAM and page file together).

**Pipefitting (23)** within 160 moves met the same limit after 16 minutes, at move 100. Within 156 the search came to its end:
15.2 billion states, 28 minutes, 21 GB, no solution. That is about what this machine can hold.

## Nine more rooms by A* with all the memory

About a billion states each, 19 to 22 GB, two to eleven minutes. No solution, only higher bounds, which is how room 28 was
found to be within reach:

| Room | Ours | Record | At least, before | Now | Growth per move at the end |
|---|---|---|---|---|---|
| Veterans of the Great War (28) | 311 | 298 | 174 | 202, later proven | 1.039 |
| Heavy Lifters (101) | 276 | 264 | 127 | 149, later 181 | 1.048 |
| Looming Threat (39) | 400 | 351 | 191 | 215 | 1.051 |
| Jewels of the Reef (30) | 326 | 326 | 164 | 176 | 1.081 |
| Cellars (9) | 388 | 388 | 196 | 210 | 1.093 |
| Reactor (81) | 193 | 180 | 93 | 106 | 1.152 |
| Parked Too Close (51) | 214 | 207 | 125 | 132 | 1.153 |
| Cool Flashlight (43) | 257 | 221 | 155 | 163 | 1.154 |
| Guppy's Puzzle (66) | 186 | 185 | 128 | 130 | 1.263 |

Room 28 stands out. With its growth held fixed, 298 moves would take some 40 billion states. Such estimates were 6 to 15 times too
high in rooms 20, 29, 47 and 102. Here it was 8 times: 4.9 billion.

## Heavy Lifters by layers

| Within | Result | States | Time | Memory |
|---|---|---|---|---|
| 264, the record | out of memory at move 125 | 5.9 billion | 149 min, on battery | 21 GB |
| 200 | out of memory at move 127 | 6.8 billion | 25 min | 21 GB |
| 180 | **no solution, at least 181** | 7.0 billion | 26 min | 19 GB |

- **The bound does little there.** The first two came to a stop at nearly the same move, so up to there the shorter length left
  hardly anything out.
- **From 149 to 180 the states grew by about 6.5 % per move**, not by the 4.8 % A* had shown at its end. A proof within 264
  is out of reach without a better bound.
- **Standby on battery.** The first search spent 141 of its 149 minutes in modern standby. Plugged in, standby did not slow
  room 28. `prove-ff2.ps1` now keeps the screen on when on battery.

## Open

- Heavy Lifters (101) and Looming Threat (39) need a better bound first.
- Heavy Weapons within 173 to 180 moves with `--memory max`: a higher bound is likely, a proof is not.
- Pipefitting: our solution is still 8 moves longer than the record. The bound does not help there.
- The estimate in the results table could use several searches of a room and the fall of the growth.
