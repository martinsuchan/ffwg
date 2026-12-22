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
| 1 | A falling load can sink into a critter | yes | 43, 86, 87, 108, 112 | with bug 6: 3 moves less in 86 |
| 2 | "Falling" marks outlive the fall | no | yes, without effect | none |
| 3 | A move after the goal is counted | yes | 112 | one move more |
| 4 | A snail goes around a corner through danger unharmed | yes | 109 | used, as in the game |
| 5 | A snail falling out of the room crawls on by itself | no | 86, 109 | none so far |
| 6 | What shared a cell is lost from it, and even falls into walls | yes, but not into walls | 43, 86, 87 | 3 moves less in 86; 5 less, but not to be played back |
| 7 | The playback of a solution leaves out what was not counted | yes | 86 | we only look for solutions that play back |

"Seen in the game" means that a run the game stored goes through it. The rest comes from reading the
game's routines, and such a reading can be wrong (see [What were our own mistakes](#what-were-our-own-mistakes)).
Since 2026-12-22 bugs 1, 2, 4, 5 and 6 are also confirmed by running the game's own code
([010](010-2026-12-22-audit.md)).

## 1. A falling load can sink into a critter

- **What happens.** A falling item takes along whatever lies in its way, and the snails stuck to it, and
  what those snails are stuck to. It does not check that there is room for them below. If one of them
  rests on a fish or a turtle, it moves a row down into the critter's cells. Small critters die of it,
  and a big fish may. A turtle survives. If the critter lives, the two share those cells from then on. What
  follows from that is bug 6.
- **Where.** Random walks (see [How this was checked](#how-this-was-checked)) reached it in Cool
  Flashlight (43), Compressed (86) and Enter the Lab (108). In Compressed the big fish dies in the same
  move. In Enter the Lab the turtle swims up and lifts a heavy frame, through a small crab and a snail
  stuck to an item. The small crab cannot hold the frame, so the frame falls back. On its way down it
  drags the crab, the snail and the item, and the snail and the item end up inside the turtle, which is
  at rest and alive.
- **Evidence.** The game's own code, run move by move, does it. None of the 113 runs of the 2007 profile passes
  through such a state. Our solution of Compressed does, and it was played in the game, see bug 6.
- **Our handling.** Both ports do what the routines do. It takes a crab or a snail in the room: only
  they hold less than what lies on them weighs, or pull a load down with them.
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

## 5. A snail falling out of the room crawls on by itself

- **What happens.** A critter that is partly outside the room leaves by itself. A snail in that place that
  still sticks to an item does not: the game lets it crawl one step instead, uncounted, and always the way
  it looks, not the way out. So the result of a move of somebody else can depend on where a snail looks.
  Everywhere else the look means nothing, as turning is free.
- **Where.** Items fall out of the room with a snail on them in Compressed (86), Botany Division (109) and
  its bonus version. In the first 260,000 states of each, both looks always led to the same result. In
  small random rooms, about one in 3,000 has a move that ends in two ways, and in some the shortest
  solution needs the snail turned first.
- **Evidence.** The game's own code, run move by move, does it.
- **Our handling.** A turn by hand is not stored, so the playback (bug 7) has the snail look the way its own last
  move left it. The searches first try both looks as two results of the same move. If the solution they find does
  not play back, they search again with the look as a part of the state. Drawn tests pin both
  ([rules.rs](../rust/tests/rules.rs)).

## 6. What shared a cell is lost from it, and even falls into walls

- **What happens.** The game keeps a grid that names one object for each cell, and everything looks there
  for its neighbours. After a move it clears the cells of what moved and draws that anew, nothing else. Where
  two objects share a cell (bug 1), the grid has the one drawn last. When that one leaves, the
  cell is empty, though the other object is still there. From then on it is missing in that cell: critters
  and items go through it there, and a support below does not find it. Nor does a wall below find an item
  that a critter hides, and the next thing that pulls at the item drags it into the wall. When it leaves
  the wall again, a hole in the wall stays behind.
- **How it ends.** The game draws the whole grid anew when a snail crawls to another cell, and when a crab
  tries to step up and cannot. The second costs no move. Then every object is back in all its cells, and
  in a shared one the later object of the room's list.
- **Where.** In Cool Flashlight (43): a snail inside the big fish lets go, the crab on it falls, and an item
  whose lower end the other fish covers goes down into the wall it stands on. A search reached it after
  some hundred million states.
- **Evidence.** The game's own code, run move by move, does it, in this place of room 43 and in random rooms
  made with shared cells.
- **What it is good for.** The record of Compressed (86) has 72 moves, the fewest without it. With it, 69 are
  enough, and the game plays them back. Even 67 are, but only with steps that are not stored: the big box sinks
  onto the big fish, which then swims out through the top of the box. Before move 47 the small crab has to try
  in vain to step to the right, and the small fish has to turn. Neither is counted. The game's own code, run
  move by move, counts 67 moves and the room as solved. On 2026-12-22 it was played in the running game, which
  took it as solved in 67 moves. The game's own playback of it fails, see bug 7.
- **Our handling.** Both ports keep the grid as the game does, and a state remembers the cells in which
  its grid is not the plain one. A crab's try in vain is not stored, so the searches leave it out, unless
  `--uncounted` asks for it. The lower bounds reckon with it: in rooms with a crab or a snail, items that
  can never move again are no walls for them, as others may go through. Three things they do not reckon
  with, and "proven" does not cover: a way through a wall (the searches leave such states out and say how
  many), what a critter that leaves drags along inside it, and shared cells where an object has to be moved
  (rooms 41, 44, 57 and 97).

## 7. The playback of a solution leaves out what was not counted

- **What happens.** The game stores only the moves it counts. A turn on the spot and a crab's step in vain
  are not stored. Playback uses the same rules and the same routine for a step of time as play; it only takes
  the next move from the stored ones instead of the keys. A fish or a snail that looks the wrong way it
  turns by itself, just before that critter's own move. Nothing else that was left out is made up for. With
  shared cells (bug 6) that can matter, and then the playback goes another way than the game did.
- **It does not stop.** A stored move that is not possible is skipped, and the playback goes on with the next.
- **Where.** Compressed (86), between moves 46 and 47. The crab's step in vain makes the game draw its grid
  anew, and the big fish hides a part of the box above the small fish. The turn lets the box fall one row
  while the small fish is still there. When that one swims down, it leaves a gap in the box, and the crab is
  later lifted through it. Without either of the two the box stays up and whole, move 52 is refused and nine
  more after it, and the room ends unsolved with 57 moves made.
- **Evidence.** Seen in the game. The game's own code, run in its playback branch on the moves the game had
  stored, does the same. With the step in vain and one turn put back, the same moves solve the room; with
  only one of the two they do not.
- **The hall of fame.** On 2026-12-22 [Fish Fillets 2 Reborn](https://ff2reborn.com/) refused the 67 moves of
  Compressed sent from the game, without saying why. It accepted 69 moves that play back without
  anything left out. So it seems to check a solution by replaying the stored moves.
- **Our handling.** Since 2026-12-22 a solution counts only if it plays back
  ([012](012-2026-12-22-only-solutions-that-play-back.md)). Compressed has one of 69 moves now, the shortest of that
  kind. The one of 67 is kept in `solutions/uncounted/`. All our other solutions play back.

## Out of reach, or harmless

- **A crab caught halfway up a step.** A crab climbs a step in two halves, up and then sideways. The game
  checks the sideways half before the crab rises and makes it at the end of the rise. If it failed then,
  the game would try again and again and the room would never come to rest. In between, the game only
  collects stars, takes away what has left the room and checks for deaths, so it seems out of reach. No
  search and none of the 118 million random moves met it. With shared cells (bug 6) a room can hang in
  this and other ways; both ports then count it as lost.
- **An item that stays outside for a while.** When an item and the snail holding it are outside, the game
  takes them out in the order of the room's list. If the item comes first, it is still held and stays, the
  snail goes, and the item goes only at the next move or turn. The searches turn a critter at once.
- **An item outside the room after a fatal move.** It can stay there and still count as present, because
  the room ends at the death before items outside are taken away. Only our own search tripped over it,
  in Coils (93) ([004](004-2026-12-20-solver-and-first-results.md)).

## What were our own mistakes

None of these mistakes were the game's:

- **In our fast physics:** shared cells were drawn wrongly, which Compressed (86) brought out (the
  overlap of bug 1); see [004](004-2026-12-20-solver-and-first-results.md).
- **In our fast physics, again:** where movers shared cells, it was still wrong in rare cases: what rests
  on what, what is pushed along, whom danger touches. Random small rooms brought it out. In Compressed
  (86) it took some legal moves for fatal, so the proof there had to be made anew; see
  [010](010-2026-12-22-audit.md).
- **In both ports:** where movers shared cells, the grid was drawn whole after every move, while the
  game draws only what moves (bug 6). And whatever stood in the lowest row inside a wall was held by the wall's
  continuation outside the room, where the game lets it fall. Room 43 brought it out; see
  [010](010-2026-12-22-audit.md).
- **In our fast physics, twice more:** an item held outside by a snail went at once whatever the order of the
  list, and in rooms where objects must get to a place, one that had left the room could still count as
  being there. Random rooms brought both out.
- **In our search by layers:** with two equal fish in a room it could leave out a move that leads to a new
  state. No room of the game has two; random rooms brought it out.
- **In our lower bound, again:** a crab that falls out of the room can take a star on the way, for no
  further move. The bound counted moves for it; see [010](010-2026-12-22-audit.md).
- **In our search:** finding the way back failed after a fatal move in Coils (93); see
  [004](004-2026-12-20-solver-and-first-results.md).
- **In our lower bound:** a crab's step up to a star was counted as two moves, so an exact search could
  miss a shortest solution. A review found it, not a run; see [007](007-2026-12-21-crab-step-star-bound.md).
- **While reading the game:** two misreadings were found by the game's own runs and fixed before any
  result. The literal port did not reset after a failed step up of a crab, and the extraction read the
  wrong one of two star counts from the profile.

The literal port is the yardstick, and the game's own runs are its check: 113 stored runs and 228 saved
positions agree with it ([003](003-2026-12-20-rules.md)). Rules that none of them touch rested on reading alone until
the port was compared with the game's own code ([010](010-2026-12-22-audit.md)).

## How this was checked

Checked once on 2026-12-21; not part of the test suite.

- **Replays.** The 113 runs the game stored (49,849 moves up to the goal) and our 111 solutions (33,603
  moves) were replayed through the literal port. After every move it looked for shared cells. Wherever
  marks were left over, the move was also made without them and the results compared. For every snail
  move around an outer corner, it checked whether a critter in the corner cell would have died.
- **Random walks.** In each of the 113 rooms there were 20,000 walks of up to 60 random moves, each
  starting from a state along the stored run. That is 118 million moves through the literal port, with
  the same checks plus one for a crab caught in a step.
