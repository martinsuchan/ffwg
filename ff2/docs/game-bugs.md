# Bugs of the original game

Where Fish Fillets 2 (the Steam release) does something that its own rules contradict. These were found
while porting the rules ([003](003-2026-12-20-rules.md)) and searching. This file is kept up to date; it is
not a dated entry of the log.

The game's designers left no description of their intent, so the test here is the game's own rules.
Something is listed when nothing else in the game allows it: two things in one place, a state that
cannot be seen, a room that never comes to rest, a move counted after the end, or a check that leaves
out a cell a critter passes.

| | Bug | Seen in the game | Met in the campaign | Effect on solutions |
|---|---|---|---|---|
| 1 | A falling load can sink into a critter | no | 43, 86, 108 | none so far |
| 2 | "Falling" marks outlive the fall | no | yes, without effect | none |
| 3 | A move after the goal is counted | yes | 112 | one move more |
| 4 | A snail goes around a corner through danger unharmed | yes | 109 | used, as in the game |

"Seen in the game" means that a run the game stored goes through it. The rest comes from reading the
game's routines, and such a reading can be wrong (see [What were our own mistakes](#what-were-our-own-mistakes)).

## 1. A falling load can sink into a critter

- **What happens.** A falling item takes along whatever lies in its way, and the snails stuck to it, and
  what those snails are stuck to. It does not check that there is room for them below. If one of them
  rests on a fish or a turtle, it moves a row down into the critter's cells. Small critters die of it,
  and a big fish may. A turtle survives. If the critter lives, the two share those cells from then on, and
  the game draws each shared cell as the object that comes later in the room's list.
- **Where.** Random walks (see [How this was checked](#how-this-was-checked)) reached it in Cool
  Flashlight (43), Compressed (86) and Enter the Lab (108). In Compressed the big fish dies in the same
  move. In Enter the Lab the turtle swims up and lifts a heavy frame, through a small crab and a snail
  stuck to an item. The small crab cannot hold the frame, so the frame falls back. On its way down it
  drags the crab, the snail and the item, and the snail and the item end up inside the turtle, which is
  at rest and alive.
- **Evidence.** From the routines only. None of the 113 runs the game stored, and none of our solutions,
  passes through such a state.
- **Our handling.** The literal port does what the routines do. The fast physics draws the grid whole
  whenever movers overlap ([004](004-2026-12-20-solver-and-first-results.md), where this cost us a
  mistake). A solution that went through such a state would rest on behaviour the game never showed us;
  none does.
- **To check in the game.** Move sequences that lead into it, 68 moves in Compressed and 671 in Enter the
  Lab, are in `tests-data/quirks/`. They are not in the repository, because they may start with a
  player's own moves.

## 2. "Falling" marks outlive the fall

- **What happens.** The game marks what moved in the last step of a fall. A marked item is not held by
  fish, and a big fish is killed only by an item that was already falling. After the room comes to rest
  the marks stay until the next move ends. So, for one move, items lying still count as falling, and
  nothing on screen shows it. The marks still matter only in a crab's step up, where the game lets
  things fall in the middle of the move. Any turn of a fish clears them, and turning is free.
- **Evidence.** From the routines only. Along the stored runs and our solutions, 3,391 moves were made
  with marks left over. In every one of them, and in 118 million random moves, the move ended the same
  without the marks.
- **Our handling.** Replays keep the marks, as the game does. The searches leave them out: they can only
  hurt, and a free turn clears them.

## 3. A move after the goal is counted

- **What happens.** While a solved room is closing, the game still takes moves, records them and counts
  them.
- **Where.** The 2007 profile's run of The Übercritter (112) reaches the goal at move 399 and is stored
  and counted as 400. It is the only one of the 113 stored runs. The other three rooms with the same kind
  of goal (109 to 111) end their stored runs at the goal, so our port sees the goal when the game does.
  Whether some records of the hall of fame include such a move is not known.
- **Our handling.** The test of the stored runs allows one move after the goal in rooms where the goal is
  not to leave. Our solutions end at the goal. The `bundled` column of the results shows the game's count,
  400.

## 4. A snail goes around a corner through danger unharmed

- **What happens.** A snail passes an outer corner in a single move, diagonally, across the corner cell.
  The game knows that cell: a star in it is collected. Danger, though, is checked only in the cell where
  the snail stops. So the snail lives even when the corner cell is next to a dangerous item, where any
  other critter but a turtle would die.
- **Where.** The 2007 profile's run of Botany Division (109) does it at move 539, and so does our
  solution there, at move 676. No other stored run and none of our other solutions passes a deadly
  corner. A player remembers that it was used for records, among them in Zoology Division (111). Those
  solutions are not public, so that was not checked. Random walks from states along the stored runs
  reach such a corner in Get the Password (89), Enter the Lab (108) and Botany Division (109), but not
  in Zoology Division. There the danger is a single cell in the middle of the room, far from where the
  snail starts.
- **Evidence.** Seen in the game: it accepted the run of 109 as solved with all stars. Had the snail died
  at move 539, the run would have ended there.
- **Beams.** These too are checked only where the snail stops, so a corner cell in a beam should be just
  as harmless. That rests on reading alone; no run goes through one.
- **Our handling.** Both ports do what the game does, so the searches may use it, and a solution that
  does is valid in the game. A drawn test pins it, together with the death of a snail that stops next
  to the same item ([rules.rs](../rust/tests/rules.rs),
  `snail_goes_around_a_corner_next_to_danger_unharmed`).

## Out of reach, or harmless

- **A crab caught halfway up a step.** A crab climbs a step in two halves, up and then sideways. The game
  checks the sideways half before the crab rises and makes it at the end of the rise. If it failed then,
  the game would try again and again and the room would never come to rest. In between, the game only
  collects stars, takes away what has left the room and checks for deaths, so it seems out of reach. No
  search and none of the 118 million random moves met it. Both ports stop with the error "a crab got
  stuck in the middle of a step", so it would not pass unnoticed.
- **An item outside the room after a fatal move.** It can stay there and still count as present, because
  the room ends at the death before items outside are taken away. Only our own search tripped over it,
  in Coils (93) ([004](004-2026-12-20-solver-and-first-results.md)).

## What were our own mistakes

None of these mistakes were the game's:

- **In our fast physics:** shared cells were drawn wrongly, which Compressed (86) brought out (the
  overlap of bug 1); see [004](004-2026-12-20-solver-and-first-results.md).
- **In our search:** finding the way back failed after a fatal move in Coils (93); see
  [004](004-2026-12-20-solver-and-first-results.md).
- **In our lower bound:** a crab's step up to a star was counted as two moves, so an exact search could
  miss a shortest solution. A review found it, not a run; see [007](007-2026-12-21-crab-step-star-bound.md).
- **While reading the game:** two misreadings were found by the game's own runs and fixed before any
  result. The literal port did not reset after a failed step up of a crab, and the extraction read the
  wrong one of two star counts from the profile.

The literal port is the yardstick, and the game's own runs are its check: 113 stored runs and 228 saved
positions agree with it ([003](003-2026-12-20-rules.md)). Rules that none of them touch, among them bugs 1
and 2 and the crab's step, rest on reading alone.

## How this was checked

Checked once on 2026-12-21; not part of the test suite.

- **Replays.** The 113 runs the game stored (49,849 moves up to the goal) and our 111 solutions (33,603
  moves) were replayed through the literal port. After every move it looked for shared cells. Wherever
  marks were left over, the move was also made without them and the results compared. For every snail
  move around an outer corner, it checked whether a critter in the corner cell would have died.
- **Random walks.** In each of the 113 rooms there were 20,000 walks of up to 60 random moves, each
  starting from a state along the stored run. That is 118 million moves through the literal port, with
  the same checks plus one for a crab caught in a step.
