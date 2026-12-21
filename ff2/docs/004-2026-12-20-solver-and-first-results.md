# 004 - The searches and the first results

**Date:** 2026-12-20

## Results

Each of the 112 campaign rooms had an exact search of 10 s, a weighted one of 15 s, 100 s of shortening the
known solution and another exact search of 30 s. The 13 rooms furthest from the record got 240 s more of
shortening. That is about five hours on 12 threads. The starting points were the player's own solutions
from the 2007 profile. The full table is in [ff2-results.csv](ff2-results.csv) and on the
[campaign map](ff2-level-map.svg).

The records here are those of 2016. Eight rooms have newer records since December 2026, among them Armory
(78) at 157 moves, the same as ours; see [005](005-2026-12-21-ff2-reborn-hall-of-fame.md).

| | Rooms | Which |
|---|---|---|
| Proven shortest | 50 | 1-8, 10-18, 25, 27, 33-35, 37, 38, 42, 44-46, 49, 52, 53, 56, 58, 60, 62-65, 67, 74, 75, 77, 82, 86, 91, 93, 98, 100, 105, 106 |
| Equal to the record, not proven | 9 | 9, 19, 20, 29, 30, 68-70, 97 |
| Shorter than the record | 1 | 78 Armory: 157 moves, record 163 |
| Longer than the record | 49 | 15 of them within 10 %, 26 within 25 % |
| No solution with all stars | 3 | 80, 103, 104 |

- **Every proven room equals its record exactly**, and no lower bound is above a record. The players
  found the optimum in all 50 rooms, and our rules agree with the game in all of them. The longest proven
  room has 346 moves (Serpent of Hanoi, 52).
- **Armory (78)** came from a weighted search from scratch (159 moves) and was shortened to 157. It is
  checked by our port of the rules only, not in the game. The lower bound is 147. (Since proven
  shortest, and equal to a newer record: see [006](006-2026-12-21-results-table-like-ff1.md).)
- **The long rooms are where we lose.** In 8 rooms our solution is more than twice the record, among them
  The Treasure Room (72, 1644 against 566), Genetics Division (110, 2125 against 1006) and Pipe Puzzle
  (90, 875 against 262). Shortening a solution of 1000 moves or more gains a few percent per run and needs
  better ideas than more time.
- **80, 103 and 104** have no solution with all stars in the profile, and weighted searches of 2 minutes
  found none either; their records are 818, 338 and 459 moves.
- Over the 109 rooms solved with all stars: 33,338 moves, against 24,485 for the records.
- **Bonus rooms** have no records and are not in the tables. Each got 30 s of exact search, and where that
  was not enough, 30 s of weighted search and 60 s of shortening. Burried Seahorse is proven at 108
  moves. Canal Crossroad Original went from 161 moves (the only bonus room in the profile) to 157. The
  other four got no solution in that time.

## Exact search

`ff2solve solve` runs A* over rooms at rest. It ends with a shortest solution, with the proof that the
known one cannot be beaten, or with a lower bound when time or memory runs out.

- **States are small.** The layout (items and stars) changes rarely, so each one is stored once and
  named by a number. The critters' places are packed next to it. Equal items and equal critters are
  sorted, so swapping them makes no new state.
- **All threads work on one search.** States with the same sum of moves made and moves still needed are
  expanded in batches. The store is split by hash into parts, and each part is written by one thread, so
  there are no locks. On 12 threads that gives about 6 million states per second. With several threads
  the solution found may differ between runs, but not its length.
- **A known solution helps.** Only shorter ones are looked for, so states that cannot lead to one are
  not stored.

### Lower bound

| Part | Why it holds |
|---|---|
| Distances of all fish to their exits add up | A fish gets nowhere except by its own moves |
| So do crabs that nobody in the room can push | The same |
| Other crabs, snails and goal items count singly, plus the critters too weak to push them | One move may shift several of them |
| Detour to each star left, best over all critters | Somebody has to touch it |
| Items that can never move again count as walls | See below |

**Stuck items.** An item is stuck if no critter strong enough finds a place to push it from, alone or in
a row with others, and it cannot fall or rise. Stuck items make distances longer, and reveal states from
which the room cannot be solved any more. In Blocked Pipes (18) this made the difference: 226 moves are
proven in 13 s, where the search had run out of time before.

## Shortening a known solution

`ff2solve improve` starts from a solution, ours or the one saved in a player's profile, and repeats these
steps:

1. **Windows.** A* looks for a shorter way between two states of the solution. Windows grow until they
   take too many states; thousands are searched in parallel. Those without a shorter way are remembered.
2. **Windows that stay close.** The same over much longer stretches, but only with the critters that moved
   there, or with items nearly where they were in the known solution.
3. **Straightening.** The critters have to reach the same places, but the items may end up elsewhere, as
   long as the rest of the solution still works. This removes pushes that nobody needs later. On
   solutions played by hand it gives most: one pass took The Bridge from 1,056 to 679 moves.
4. **Drifting.** Parts are replaced by others of the same length, and moves of different critters are
   interleaved differently. It costs nothing and opens new windows.
5. **The whole room**, keeping the items near the known solution, as far from it as memory allows.
   Blocked Pipes went from 260 to the record of 226 that way.
6. **Kicking.** When nothing else helps, one arrangement of the items on the path is forbidden in some
   window. The way around may be a few moves longer, and the steps above then shorten it again. That took
   Stopper (21) from 230, where everything else had got stuck, to 218.

None of this proves anything. Every result is replayed by the literal port of the rules before it is
stored.

## How the searches were checked

- On the rooms small enough for it, a plain breadth-first search without estimates or packed states finds
  the same lengths as A*: 10 rooms, and the ways to 239 single states in them
  ([search.rs](../rust/tests/search.rs)).
- A working room that loads states, tries moves and takes them back again ends up exactly as a new room
  would: drawn tests and the differential test check the grid after every move taken back.
- The lower bound is never above the moves really left, and never drops by more than one per move, along
  all the stored solutions ([estimate.rs](../rust/tests/estimate.rs)). This test caught two mistakes
  while the bound was being written.

## A mistake in the fast physics, found in Compressed (86)

The search in room 86 stopped every time with "a step of the solution cannot be repeated": the path it
had found could not be played again move by move. The fast physics did not depend on the state alone.

- **Cause.** In this room a load can sink a row into the big fish (see [003](003-2026-12-20-rules.md)).
  The fast physics drew its grid piece by piece and assumed that no two movers share a cell. Taking such
  a move back erased the load together with the fish's cells, and loading a state with an overlap drew the
  shared cells with the wrong owner. Later moves in the same working room then saw holes or wrong
  neighbours, so the search could invent moves and miss real ones.
- **Fix.** When movers overlap, or did before a change, the grid is drawn whole, in the game's order. It
  costs 2 to 6 % of the speed. Rooms 18 and 67 expand exactly as many states as before.
- **Found by** comparing a working room that is used over and over with a new one, on 300,000 states
  of room 86, and then the literal port on the cases that differed. Both kinds of overlap are now drawn
  tests, and the differential test compares who is in each cell.
- **Consequences.** Every solution had been replayed by the literal port before it was stored, so none was
  wrong. The bounds, and with them the proofs, came from searches that could have missed moves. All of
  them were set back to 0 (`ff2solve verify --forget-bounds`) and found again with the fixed search.
  All 44 rooms proven before were proven again, with the same lengths.

## A second mistake, in Coils (93, file IceTrap)

Every search of room 93 that reached the end stopped with "mover in an impossible place". It was there
from the start: the first long run had failed on this room without anyone noticing, because the error
went to a log nobody searched.

- **Cause.** A search keeps only its packed states and finds the moves between them again at the end, by
  trying every move from each state. In this room a fatal move can leave an item outside the room that
  still counts as present, and packing that state failed.
- **Fix.** Only moves that end at rest can lie on the way, so the others are skipped before packing. The
  room is now solved exactly in 60 moves, proven, in under a second, and that is a test
  ([search.rs](../rust/tests/search.rs)).
- **Since then** every long run ends with a search of its log for errors.

## What did not help

Tried on the hard rooms and removed again:

- **Searching by whole actions:** a critter swims anywhere and does something in one step, and only
  states where something happened are kept. There are fewer states, but each costs roughly 10 to 25 times
  as much. The exact search was as fast or faster, and shortest too. Some rooms, such as Blocked Pipes,
  have no solution at all in that form.
- **A price on changing the critter**, or on leaving one behind on its way.
- **Weighted search towards the final arrangement** of the items in the known solution.

A plain weighted search (`solve --weight 8`) is worth a try, though. It found the 159 moves for Armory
(78).

## Open

- **Check Armory (78) in the game.** The 157 moves can be typed in from
  [the solution file](../solutions/078_TheAlienWeapons.txt). Since then Hendrek has sent a result of
  the same length ([005](005-2026-12-21-ff2-reborn-hall-of-fame.md)).
- **Long rooms.** The shortening gets stuck far above the record in rooms of 400 moves and more. Ideas:
  longer windows only around the slow parts, searches split at points where a room is clearly divided
  into stages, and starting points from other players' solutions (the Blue Camel videos cover every
  room).
- **80, 103 and 104** need a first solution with all stars: a better saved game, or a search in stages.
- **The bonus rooms** got only a quick try.
- Proving more rooms needs more memory or a better lower bound; most of the 9 rooms equal to the record
  have a bound well below it.
