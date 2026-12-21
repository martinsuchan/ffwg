# 006 - The results table as in the first game

**Date:** 2026-12-21

`docs/results.*` is now [ff2-results.csv](ff2-results.csv) and [.xlsx](ff2-results.xlsx); the first
game's table became `solver/docs/ff1-results.*` at the same time. The columns follow the first game's:

| Columns | |
|---|---|
| `#`, `chapter`, `room` | Number in the hall of fame, chapter, English name |
| `best`, `bundled`, `our` | The record; the player's own solution of 2007 with all stars, which we started from; ours |
| `width`, `height`, `items`, `stars` | Size of the room, movable items, stars |
| `critters` and one column per kind | All critters, then small fish, big fish, small crab, big crab, seahorse, turtle, snail |
| `proven`, `bound`, `bound %` | As in the first game: the bound as a share of the shortest solution known |
| `expanded`, `stored`, `time`, `memory` | The exact search behind the bound; for unproven rooms `time` and `memory` estimate the proof |
| `status` | Proven, equal to the record, longer, no solution |

- **Filtering by critters.** A kind that is missing is a blank cell, so a filter on any of the seven
  columns picks the rooms with that kind, and several filters combine: a seahorse and a turtle, only
  fish, and so on. The workbook writes their titles upright in narrow columns.
- **Colours** as in the first game: `bundled` is green where the player's own solution already held the
  record (34 rooms), `our` where ours is proven shortest, pale green where it equals the record without a
  proof.

## The campaign map

[ff2-level-map.svg](ff2-level-map.svg) (before: `level-map.svg`) is laid out as the game's own map: the
Fischwagen bottom left, the Übercritter top right, in three rows of chapters from the bottom. In a chapter
the rooms rise from its name, one column per chain; a branch starts beside its parent. Each chapter has the
colour of its symbol on the game's map, as the branches of the first game's map have theirs. A room shows
its number and name, our moves against the record, its stars, and a bar with the bound as a share of the
shortest solution known; a thick green frame marks a proven one. It is 2122 by 1808 points instead of
1250 by 3016.

## The search behind a bound

A solution file now has one more line, which `store::record` writes with the bound:

```
search: 85795420 expanded, 85795420 stored, 12.9 s, 1572661686 bytes, growth 1.0584
```

It is the exact search that showed the bound, or the latest one at the same bound when none was known.
`growth` is how many times more states each further move of f cost near the end. From it the table
estimates, as the first game's does, what an exact search would need to reach the shortest solution
known: `growth^(shortest − bound)` times the time and the memory. These are orders of magnitude, not
schedules.

The growth is measured over the last stretch of at least 4 moves of f in which the expansions grew at
least eightfold. The first game's solver takes the nearest mark with an eighth of the count and gives up
when it is less than 4 moves back; a search that more than doubles with every move then never gets a
number, and in this game that is common.

To fill the new columns, every room was searched again: the proven ones with a new proof, the others
with an exact search of 40 s. All 112 rooms of the campaign now have the line; the two bonus rooms with
a solution do not.

## Results of the run

- **All 50 proven rooms were proven again**, none in more than 28 s or 2.8 GB.
- **The bounds rose in 60 of the 62 other rooms**, and fell in none: before, most came from 10 s
  searches. The largest steps: Trash Compactor (83) from 107 to 265, Pearls of Wisdom (48) from 135 to
  231, Rescue Guppy (22) from 129 to 171.
- **Armory (78) is proven at 157 moves**, the record Hendrek set in December 2026. The 40 s search
  stopped at 156; a second one finished in 39 s and 1.9 GB. That makes 51 rooms proven, 9 equal to the
  record without a proof, 49 longer and 3 without a solution with all stars.
- `verify` replays all 109 solutions without a fault.
- **Estimates.** For 35 of the 61 unproven rooms the estimate is more than 100 years. Four are
  estimated at a few minutes and under 11 GB or close to it: Trash Compactor (83), Memory Heap (94),
  Pearls of Wisdom (48) and Rescue Guppy (22, 16 GB). Ghost in the Machine (84), Garden Wall (26) and
  Junction (19) are estimated at 10 to 23 minutes, but at 79 to 141 GB. An exact search that reaches the
  record either finds a solution of its length or shows that the record cannot be beaten.

## Six of them searched

Six rooms with estimates of 2 to 10 minutes got an exact search each, with 10 to 15 minutes and 11 GB
(17 GB for the last four, 17.5 GB for the second try at Ghost in the Machine):

| Room | Before | Now | Record | Search |
|---|---|---|---|---|
| Trash Compactor (83) | 396, at least 265 | 349, proven | 349 | 92 s, 5.7 GB |
| Memory Heap (94) | 224, at least 148 | **174, proven** | 190 | 51 s, 3.4 GB |
| Pearls of Wisdom (48) | 292, at least 231 | 285, proven | 285 | 191 s, 14 GB |
| Rescue Guppy (22) | 221, at least 171 | 209, proven | 209 | 50 s, 5.2 GB |
| Stairway to Freedom (59) | 263, at least 140 | 165, proven | 165 | 149 s, 13 GB |
| Ghost in the Machine (84) | 334, at least 268 | 302, proven | 302 | 209 s, 16 GB |

- **Memory Heap is the first room where we are below the record.** It has 174 moves against 190, held by
  jaromir since 2008. Only 44 players had solved the room with all stars by 2010. The solution goes
  through none of the unconfirmed behaviours of [game-bugs.md](game-bugs.md): no shared cells, and the
  10 moves made with leftover "falling" marks end the same without them. No snail goes around a deadly
  corner either. It is checked by our port of the rules only. Played in the game, it would be the
  strongest test of the rules so far.
- **The records of the other five are the optimum**, as in every proven room but Memory Heap.
- **The estimates** were too high for five of the six, by up to five times, and too low for one:

  | Room | Estimated | Took |
  |---|---|---|
  | Trash Compactor (83) | 1.8 min, 8.3 GB | 1.5 min, 5.7 GB |
  | Memory Heap (94) | 1.9 min, 8.7 GB | 51 s, 3.4 GB |
  | Pearls of Wisdom (48) | 2.0 min, 9.8 GB | 3.2 min, 14 GB |
  | Rescue Guppy (22) | 2.4 min, 16 GB | 50 s, 5.2 GB |
  | Stairway to Freedom (59) | 4.2 min, 28 GB | 2.5 min, 13 GB |
  | Ghost in the Machine (84) | 10 min, 79 GB | 3.5 min, 16 GB |

- **Pearls of Wisdom** stopped twice at 273, with 11 GB and with 13 GB alike, while only 10 GB were in
  use. The search thought it needed 4 GB more for its hash tables, when it needed 32 MB. The table of
  states has 64 parts, and each part doubles its hash table by itself when it is 4/5 full. By then 63
  had doubled; the check counted all 64 as about to double again. Now it leaves out those that have
  doubled (`search::table_growth`, tested in `only_tables_near_full_grow`). No other room had stopped for
  memory before. With the fix the search reached 281 in 13 GB, and with 17 GB allowed, after some
  programs were closed, it found 285 moves.
- **Ghost in the Machine** first stopped at 300, two moves short of the record. This time the memory was
  really out: the hash tables were 4/5 full, and doubling them takes 4 GB. Now a search without memory
  for bigger tables fills the ones it has up to 15/16 and only then stops. Two more rules go with it:
  - The decision is made for all parts at once. They fill alike, and doubling a few of them would only
    take the memory from the states.
  - The tables double only if that leaves room for more states than the old ones would still take.

  A test runs Pistons (45) with and without memory for bigger tables: same bound, same number of states
  (`search_without_memory_for_bigger_tables_fills_them`). Ghost in the Machine ended with its tables
  87 % full, so it needed the change.

## The three with the highest bounds

Then the three unproven rooms whose bounds were the closest to the shortest solution known, one after
another with 15 minutes and 18 GB each. No proof was expected; one came.

| Room | Before | Now | Record | Search | Estimated before |
|---|---|---|---|---|---|
| Junction (19) | 154, at least 130 | 154, at least 146 | 154 | out of memory after 225 s | 23 min, 141 GB |
| Cool Flashlight (43) | 265, at least 157 | 265, at least 176 | 221 | out of memory after 221 s | 6.5 h, 2.1 TB |
| Garden Wall (26) | 215, at least 144 | 203, proven | 203 | 149 s, 13 GB | 19 min, 128 GB |

- **Garden Wall's record is the optimum.** The estimate was ten times too high, the most so far.
- **The number of states grows more slowly the further a search gets**, and the estimate carries on with
  the growth measured at its end. So it is mostly too high, the more so the further away the goal is.
  Junction's growth per move fell from 1.16 to 1.12 with the longer search, and its estimate from 141 to
  43 GB; Cool Flashlight's fell from 2.1 TB to 862 GB.
- **Junction and Cool Flashlight had 88 to 91 % of their hash tables full**, thanks to the change above.
- That makes 58 rooms proven (one of them below the record), 9 equal to the record without a proof,
  42 longer and 3 without a solution with all stars. Over the 109 rooms with all stars: 33,080 moves,
  against 24,467 for the records.

## The two with the fewest moves

Last, the two unproven rooms with the shortest records, again with 15 minutes and 18 GB each:

| Room | Before | Now | Record | Search | Estimated now |
|---|---|---|---|---|---|
| Three Pack (70) | 89, at least 54 | 89, at least 62 | 89 | out of memory after 225 s | 27 h, 7.3 TB |
| The Den (102) | 277, at least 76 | 277, at least 94 | 127 | out of memory after 275 s | 2.9 h, 663 GB |

- **Few moves do not make a room easy.** Three Pack has 1.25 times more states with every move, the most
  of the rooms searched here; Garden Wall had 1.03 and was proven at 203 moves. A billion states got it
  8 moves further than 215 million did.
- **Three Pack first stopped at 58 with 11 GB, for a false alarm.** The search stops when Windows starts
  paging it out, and took memory reserved but not used yet for that. Its queues reserve up to twice what
  they hold, and Three Pack has long ones; 9.5 GB of RAM were free. Now the check counts only while less
  than twice the floor is free, here 2 GB (`paging_counts_only_when_ram_is_short` in
  [memory.rs](../rust/tests/memory.rs)). No other run had stopped for it.
- **The Den went from 277 to 248 moves** with 10 minutes of `improve` (`--whole 60000000 --memory 16`).
  Most of it came within the first 150 s, the last move after 224 s. The record of 127 is about half of
  that, so it probably solves the room in another way, which shortening our solution will hardly find.
- The number of proven rooms did not change. The 109 rooms with all stars take 33,051 moves now.
