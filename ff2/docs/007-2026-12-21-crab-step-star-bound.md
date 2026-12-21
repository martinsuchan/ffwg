# 007 - A bound one too high for a crab's step to a star

**Date:** 2026-12-21

A review of the solver found a mistake in the lower bound. In rooms with a crab and a star it could be
one higher than the moves really left, so an exact search could miss a shortest solution and call a
longer one proven.

## The mistake

- **The rule.** A crab climbs a step in one move with two halves, up and then to the side
  ([game-bugs.md](game-bugs.md)). It takes a star that it touches halfway, and so does a critter that it
  carries.
- **The bound** measures the way of each critter to a place on the star. For a crab below the star that
  was one move up, and then one to the side to go on: two moves for what the game does in one.
- **An example**, in a room drawn for the test. The crab starts below the star and leaves on the left:

  ```
  #######
  ...*..#
  .#.cc.#
  #######
  ```

  Four moves solve it, and the second takes the star. The bound fell from 4 to 2 with that move, and a
  search within four moves ended with "no solution".
- **The fix** (`to_stars` in [estimate.rs](../rust/src/estimate.rs)): in rooms with crabs, the places
  beside one on the star count as well, for all critters that a crab can lift. A snail's way around an
  outer corner was already handled like this.
- **Why no test had found it.** The bound was checked along the stored solutions and around them, and
  the mistake never showed there. The new test `crab_takes_a_star_while_rising_onto_a_step`
  ([rules.rs](../rust/tests/rules.rs)) makes every move in every state of two drawn rooms, and compares
  the exact search with a breadth-first one. It fails without the fix.
- **How often.** Before the fix, 83 states in 11 of 30,039 random rooms with crabs and stars had a bound
  one too high. With it, there were none in 30,077. These random rooms are not part of the test suite.

## What it means for the results

Only rooms with a crab and a star are touched. Of the proven ones these are six:

| Room | Moves | Now |
|---|---|---|
| 13, 15, 60, 91 | as before | the same length found by a search without any lower bound |
| Parrot the Guardian (53) | 201 | proven again with the fix, on a copy of the solver |
| Pearls of Wisdom (48) | 285 | proven again with the fix, see below |

**Pearls of Wisdom (48) is proven at 285 moves, now without the mistake.** Its bound was set back to 0
(`verify 48 --forget-bounds`) and searched again: all 772,209,268 states within 284 moves, 200 s, 13.8
GB, no solution. The search before had reached 285 with 715,311,946 states expanded. So the number of
proven rooms stays at 58, and no record or solution changed.

## Open

- **The bounds of 20 unproven rooms may be one too high**: 40, 41, 47, 50, 54, 57, 72, 73, 76, 79, 80, 81,
  95, 96, 102, 103, 107, 109, 111 and 112. They still come from searches without the fix. To renew them, set
  them back with `--forget-bounds` and search again.
- **`improve` used the same bound.** In rooms with a crab and a star it may have missed windows that are
  one move shorter.
