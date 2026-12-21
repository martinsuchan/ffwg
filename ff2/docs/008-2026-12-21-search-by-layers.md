# 008 - A search by layers in a few bytes per state

**Date:** 2026-12-21

A* needs about 20 bytes for every state, so it ends at about a billion of them on a machine with 32 GB.
Most of these bytes serve to find a way nobody knows yet. For most open rooms a good solution is known,
and the question is only whether a shorter one exists. The first game's solver has a search for just that
([solver/docs/050](../../solver/docs/050-2026-12-18-layer-search.md) and 053), and the
Snakebird solver one like it. Now this one has it too:

```
ff2solve solve 19 --layers                 # within one move less than the best solution known
ff2solve solve 19 --layers --max-moves 154 # within 154 moves: finds a solution of its own
```

## How it works

- **Layer by layer.** All states one move from the start, then all that are two moves away, and so on. A
  state is dropped when its moves and A*'s own lower bound together exceed the length asked for. The bound
  is never too high, so an empty layer proves that there is no solution of that length.
- **A state is one integer**: the number of its layout (items and stars) times the ways the critters can
  stand, plus the number of the way they do, counted without gaps.
- **The table of known states keeps only a part of that integer**, mostly 16 bits. The place in the table
  tells the rest, so no state is ever taken for another. All threads insert at once.
- **No moves, parent or estimate are stored.** The moves follow from the layer.
- **The moves of a solution** come from further searches that halve the way each time. A proof needs none
  of it, so it does without the 4 bytes per state that this takes in the lists.
- **The way straight back is left out.** When a fish swam without moving anything, the opposite move only
  leads to where it came from.

It is simpler than the first game's: turning costs nothing in this game, so states do not differ by the
way fish face, and its rules for turns are not needed.

Three rooms have too many ways for the critters to stand: The Treasure Room (72), Enter the Lab (108)
and The Übercritter (112). There `--layers` says so and stops.

## Results

**Junction (19) is proven: 154 moves is the shortest solution**, as long as the record. A* had run out of
memory at a bound of 146. That makes 59 rooms proven.

| Room | Search | States | Time | Memory |
|---|---|---|---|---|
| Junction (19) | A*, stopped at 146 | 981 M | 225 s | 17 GB |
| | layers | 1,620 M | 232 s | 12 GB |
| Pearls of Wisdom (48) | A* | 772 M | 200 s | 13.8 GB |
| | layers, `--memory 5` | 772 M | 116 s | 4.1 GB |
| Parrot the Guardian (53) | A* | 107 M | 20.5 s | 1.7 GB |
| | layers | 107 M | 12.2 s | 0.7 GB |
| Blocked Pipes (18) | A* | 86 M | 11.6 s | 1.5 GB |
| | layers | 86 M | 6.8 s | 0.7 GB |

The table takes its size from the memory allowed, 70 % of it at most, and grows fourfold at a time. So the
memory says more about the size of the table than about the need: full, it takes little more than 2 bytes
per state.

### Forgetting

With `--forget` a full table drops its oldest states for new ones. That is safe: a state is turned away only
if it is in the table, so forgetting can only make the search look at one again. But here states come back
later than in the first game. Room 53, 106.6 million states without it:

| Table | Holds | States looked at | Time |
|---|---|---|---|
| 0.25 GB | all | 106.7 M | 12 s |
| 0.1 GB | half | 181.5 M | 20 s |
| 0.05 GB | a quarter | 832 M | 127 s |

So it helps when the table is a little too small, not when it is several times too small.

## What was measured on the way

- **Most of the time goes into the rules**: a third to a half into making moves, another sixth to a fifth
  into putting the room into a state. The table takes about a tenth.
- **Putting a room into a state** now draws only the critters that differ. A* uses it too, but gains
  little.
- **Leaving out the way back** and that together: 15 to 20 % less time in rooms 18 and 53.
- **Looking into the table without its lock** made no difference, so the simpler code stayed.

## How it is checked

- **Every layer against a plain search** with ordinary rooms and hash sets
  ([layers.rs](../rust/tests/layers.rs)): the same number of states in each, for rooms up to 100,000 states,
  within the shortest length, one move less and three more. With 1 to 4 threads, and with tables that grow,
  overflow or forget.
- **Against A***: the same number of states, bound and growth in 14 larger rooms, and in 18, 48 and 53
  by hand. 48 matches to the state: 772,209,268, in 12,480,871 layouts.
- **Every solution** it finds is replayed by the literal rules.
- **The table** has tests of its own, one of them with a list kept for every line.

## In the files

- The `search` line of a solution file ends with `, by layers` for such a search, and the results table has
  a new column `method`.
- A search by layers that is stopped is not recorded. It knows no more than how many moves it has tried.

## Open

- **Rescue Agent T (97)** is next by A*'s growth: some 15 billion states, about 48 GB. These estimates are
  mostly too high; Junction's was 2.4 billion. Its goal is not part of the lower bound at all, and adding it
  should help more than memory.
- **The lists** of the current and the next layer take 8 bytes per state. They are sorted, so they could be
  stored as differences.
- **`improve` still uses A*** for its windows.
