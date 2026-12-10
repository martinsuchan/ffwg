# 039 — Item scenarios: one small level per classic situation (2026-12-07)

The 18 micro levels (`tests/.../Micro/Levels`, [015](015-2026-11-13-micro-level-regression-suite.md))
exist to test search: pruning, heuristics, stuck detection. The rule tests
(`SyntheticRuleTests`, `FishAsObstacleTests`) check single moves. Neither is a set of
*playable* rooms covering the situations a player has to learn. Lifting, swimming down
with a load, pushing an item off a fish's back, stacks, propping and handing over had
no level at all.

New: `solver/scenarios/*.lvl`, 12 rooms, each 10–20 moves. Each one teaches one thing
and records how it goes wrong. The same files are the warm-up for agents in `ffgame`
([038](038-2026-12-07-agent-harness.md)); see "In ffgame" below.

## Format

This is the micro-level format. Its parser moved from the test project to
`FishFillets.Physics/LvlFormat.cs`, so `ffgame` reads it with the same code. It returns the
level and every header line; `MicroLevel` interprets the test headers on top. The format
gains two header keys:

```
# lesson: Swimming up under a light item lifts it on your back. ...
# trap:   uruuu d -> dead     (down with the lid on its back)
```

A `trap` is a line of moves whose last move is the mistake. Every move before it must
be legal, and the position before it must still be solvable. The last move then:

- kills a fish (`dead`);
- leaves everyone alive but the level unsolvable (`lost`);
- or is refused by the engine (`blocked`), which pins "the small fish cannot push or
  lift steel".

Spaces in the move string are ignored, and text after the outcome is a comment.

## Checks (`Micro/ScenarioTests.cs`)

Everything is judged against the independent oracle (`ReferenceBfs`), never against a
solver under test:

1. 10 ≤ optimum ≤ 20, a lesson, at least one trap.
2. The oracle's optimum equals `# expect`, and its path replays.
3. Every trap is walked along the oracle's own edges, and the claims above are checked
   state by state.
4. The default A* finds exactly the optimum.

The set stays out of the solver matrix and out of `micro-baseline.csv` (decided when
the work was planned): it pins rules, not search internals. Names must not collide with
`Micro/Levels`, because `ReferenceBfs` caches by name; a test checks this. A mutation
check (one trap's outcome flipped) fails as it should. The whole set runs in under a
second.

## The set

| level | situation | opt. | trap(s) |
|---|---|---|---|
| `push-light-pit` | the small fish swims over a block and pushes it back into a pit; pushed toward the exit it wedges in the doorway | 18 | small leaves early → lost; big pushes toward the exit → lost |
| `push-heavy-row` | one push moves a row; a row with steel is for the big fish; the small one waits in an alcove | 20 | small pushes the row → blocked |
| `push-item-out` | a goal_out block leaves across the edge; push it from the far side | 12 | push it against the wall → lost |
| `lift-light-lid` | rise under a lid, carry it, swim off sideways | 11 | swim down with it → dead |
| `lift-light-stack` | the small fish lifts a stack of light items (weights do not add up), not one with steel | 18 | the steel-topped lid → blocked; down → dead |
| `lift-heavy-hold` | the big fish lifts a steel lid and holds it until the small fish is through | 19 | down under steel → dead; big leaves early → lid drops back → lost |
| `drop-wait-below` | a light item falling on a fish kills: wait until the big fish has left the shaft | 16 | push it over the shaft now → dead |
| `drop-onto-step` | an item landing on a wall and a fish at once does not kill | 13 | big rises one cell first → dead |
| `prop-heavy-on-block` | push a light block under a steel overhang before the carrier swims off | 10 | carrier swims down → dead; small leaves → lost |
| `handover-light-bar` | the other fish takes the load over, then the carrier can go | 10 | carrier swims down → dead; small leaves → lost |
| `handover-heavy-bar` | steel on both fish: the big one holds until the small one is out | 10 | big leaves first → small crushed → dead |
| `push-off-back` | never push an item lying only on a fish; let the carrier swim out from under it | 13 | push it → the big fish dies |

## What the engine ruled out

The planned catalogue had 18 entries; designing against the oracle showed that some
cannot exist in this engine:

- An item on a fish's back never moves **sideways** with the fish. The fish slides out
  from under it, and the item falls straight down in its column. So there is no
  carrying across, and no "set it down on a ledge": a lifted item can only come back
  down where it came from.
- Pushing an item that rests only on fish kills the fish under it. So a fish cannot
  act as a bridge for an item pushed across a gap; that is `push-off-back`'s trap.
- "Sliding an item into place" is therefore just pushing it into a pit or under an
  overhang (`push-light-pit`, `prop-heavy-on-block`). "Dodging" is ordering
  (`drop-wait-below`, `drop-onto-step`). The chain lesson merged into `push-heavy-row`.

## How the rooms were made

They were made with a scratch tool (not in the repo). It compiles `MicroLevel.cs` and
`ReferenceBfs.cs` against the engine, and for a `.lvl` it prints:

- the optimum and one optimal path;
- the state count;
- the shortest lines anywhere that end dead or lost (a trap finder);
- the verdict of each `# trap`;
- the board after a move string.

Most traps came from the finder rather than from the plan. Three levels were also
played in `ffgame` through a JSON export, and they agree: the trap kills, and the
solutions solve.

## In ffgame

At first the set lived in the test project (`Micro/Scenarios`). It moved to
`solver/scenarios/` once `ffgame` needed it at run time; `Corpus.ScenariosDir` finds it
beside `solver/levels`.

- `ffgame new lift-light-lid` takes a scenario by name. The corpus is tried first, and
  no names collide. Any `.lvl` or `.json` path works as well.
- `ffgame levels` lists the scenarios after the levels, with size, optimum and tags.
  The lesson is not shown before solving.
- The `# expect` optimum is the reference for "Shortest possible: N moves" and for the
  report's efficiency.
- Once solved, the `# lesson` line is printed. Traps are never shown.
- `scripts\play-agent.ps1 -Level lift-light-lid,push-light-pit` runs agents on
  scenarios like on any level.

The harness tests cover: playing by name, with the lesson after solving and efficiency
1.0; `levels` listing every scenario; a path to a `.lvl`, through its trap; and a broken
`.lvl` rejected with the parser's message. `ScenarioTests` checks that `Corpus` and the
tests see the same set.

## Open

- Possible additions:
  - steel crushing the small fish through a light item (stress through a stack);
  - a steel goal_out item;
  - a stack collapse.
- If any of these levels turns out to stress the search, move it to `Micro/Levels` so
  the matrix covers it.
