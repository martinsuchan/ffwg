# 009 - A lower bound for rooms where an object has to be moved; Rescue Agent T proven

**Date:** 2026-12-21

**Rescue Agent T (97) is proven: 217 moves is the shortest solution**, as long as the record. That makes
60 rooms proven.

Seven rooms end when somebody moves a marked object: Rescue the Little Crab (10), Rescue Guppy (22),
Rescue the Seahorse (36), Rescue the Snail (41), Rescue the Other Snail (44), Rescue King Crab (57) and
Rescue Agent T (97).
Until now the lower bound knew nothing of that goal. In rooms without stars it was 0 everywhere, so
A* and the search by layers had nothing to drop.

## The proof of 97

The search by layers within 216 moves, still without the new bound, found no solution. It stored
900,589,999 states in 3.2 minutes and 11.8 GB. The 15 billion states that doc 008 expected from A*'s
growth were far too many: the growth fell from 1.06 per move at 135 moves to 1.03 at 165.

## The bound

The last move need not touch the object. In 97 it pushes away a block at the bottom, and the heap with
the object falls. In 57 a long row of items is pushed against it. So the bound counts the moves until
anything can happen to the object's **heap**: the items that touch it, directly or through each other.
While nothing outside touches a heap, none of its items can move: whatever pushes, carries or presses an
item touches it. So the heap is first set in motion by one of these:

- **A critter that holds it.** Without critters some of its items would fall or rise, so the heap may
  move at once.
- **A critter that gets to a place where it acts on the heap.** A fish acts with a push. Nothing but the
  heap and the walls must be in the way, and no item may be too heavy. A crab also acts when it stands on
  the heap or under it, and when another critter could push it into the heap. A snail acts wherever it
  touches the heap. A fish needs one more move for the push; a crab may climb onto the heap and push in
  the same move.
- **An item of another heap that comes to touch it.** That heap had to be set in motion first. From
  then on each move brings the item closer by at most one cell to a side and one up, as in the other
  bounds.

That gives a shortest path: a critter's way to some heap, then from heap to heap to the object's. The part
from heap to heap depends only on the layout. So each layout gets a field per critter, place -> moves, made
once like the maps for stuck items. A field takes 1 byte per place. Equal fields are stored once, in at
most 2 GB, which the memory guard sees.

Stuck items are walls for the critters, and so are the items of the object's heap: they stay where they
are until the end of the way.

**Why it never drops by more than one per move:** if a heap moves in a move, or something new comes to
touch it, one move was enough for that before, and items come closer by at most one. Otherwise the heap is
the same as before, and only distances have changed.

A critter that is partly outside the room goes on by itself. Steps from such places cost nothing, though
the rules let a critter leave only through free cells, so it pushes nothing on the way.

## What it brings

| Room | Within | States before | States now | Time before | Time now |
|---|---|---|---|---|---|
| Rescue the Little Crab (10) | 138 | 1.82 M | 1.22 M | 0.5 s | 0.5 s |
| Rescue Guppy (22) | 208 | 273.8 M | 258.6 M | 30.4 s | 29.8 s |
| Rescue the Seahorse (36) | 60 | 18.3 M | 9.2 M | 3.1 s | 1.9 s |
| Rescue the Snail (41) | 60 | 17.0 M | 15.2 M | 3.3 s | 3.3 s |
| Rescue the Other Snail (44) | 115 | 6.94 M | 6.41 M | 1.0 s | 1.0 s |
| Rescue King Crab (57) | 60 | 1.08 M | 0.76 M | 0.3 s | 0.4 s |
| Rescue Agent T (97) | 216 | 900.6 M | 840.5 M | 195 s | 217 s |

Fewer states always. The time is about the same, because making the fields costs 10 to 50 µs per
layout. Along the known solutions the bound is 10 to 30 in 36 and 57, but mostly 9 in 97: a critter
whose way to the heap is short, if it could pass through the items in its way. The truth is often several
times that. In random small rooms the bound is 33 to 39 % of the true distance on average.

## Also changed

- **A layout's tag is made outside the lock** of its part of the table. Two threads that meet a new
  layout at once may both make the tag. Stuck items gain from it too.
- The estimate keeps the number of the map for the stuck items in the layout's row of fields, so the
  tag holds both numbers.
- **The results table**: `bundled` is now the best solution we have, the one in `ff2/solutions`, as in
  the first game's table it is the one in `legacy/solution`. The column `our` said the same and is gone,
  and so is the player's own solution of 2007, which `bundled` showed before (doc 006).

## How it is checked

- **Random small rooms** with a marked object, against the true distance of every reachable state from a
  plain breadth-first search: 117,000 rooms and 33 million states, with crabs, with sunk loads and with all
  goals. The bound was never too high and never dropped by more than one per move.
- **The checks catch mistakes.** Six deliberate ones were all found: a heap that is held, the action
  within the same move, a crab's weight, a crab pushed by another critter, the way from heap to heap, an
  item one move too far. Two went unnoticed: free steps for a critter that leaves, which pushes nothing
  anyway, and places where an item has sunk into a critter, which the random rooms hardly ever reach.
  Both rules only lower the bound, so they stay.
- **Drawn rooms** in [rules.rs](../rust/tests/rules.rs): a push, rows with light and heavy items, an
  item in between, a heap held by a fish, a big crab pressing ice, a crab between a heavy item and a big
  fish, an item that falls on ice, a star, a walled-in object. Each gives the bound at the start, the
  shortest length breadth first and by A*, and no drop by more than one anywhere.
- **Along our solutions** of the seven rooms ([estimate.rs](../rust/tests/estimate.rs)).
- **The same lengths and proofs** as before in 10, 22, 44 and 97.

## Open

- **The bound in 97** stays low because a critter may pass through any item that has not moved yet. A
  bound that knows which items are in the way would depend on all critters at once, and could not be made
  once per layout.
- **36, 41 and 57** remain unproven: in a minute the search by layers gets to 62 to 89 moves, below
  their bounds of 71, 72 and 99. Their best solutions are far longer than the records (451, 305 and 382
  against 275, 207 and 249).
- **Stars** are bounded apart from the object: the larger of both bounds counts, not their sum.
