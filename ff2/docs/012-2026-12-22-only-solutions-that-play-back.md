# 012 - Only solutions that the game can play back

**Date:** 2026-12-22

The 67 moves of Compressed (86) from [010](010-2026-12-22-audit.md) were played in the running game. It took the
room as solved, but its own playback of them fails, and so does the hall of fame. A solution that cannot be shown
to anybody is of little use, so the solver now looks only for those that play back.

- **Compressed takes 69 moves**, proven, against 72 of the record. The hall of fame accepted 69 moves the same day
  ([game-bugs.md](game-bugs.md), 7). The 67 are kept in `solutions/uncounted/`.
- **It was the only one.** All 111 stored solutions solve their rooms in the game's own playback code.
- **Every proof and bound stays.** The old searches allowed more than the new ones, so what they ruled out
  stays ruled out.
- **The speed is the same** in the three rooms measured (49, 60 and 38), with the same number of states.

## What was wrong

The game stores the moves it counts, and nothing else. Its playback makes them one after another and turns a
critter by itself when it looks the wrong way for its own next move. Two things a player can do are lost:

- **a crab's step in vain**, which makes the game draw its grid anew. That matters only where objects share cells;
- **a turn by hand.** It matters when a snail falls out of the room, which then crawls the way it looks, and
  after a step in vain, as the room comes to rest once more.

Our searches used both, and our check of a solution put them back in where they were missing. Details:
[game-bugs.md](game-bugs.md), 5 to 7.

## Three sets of rules

| Rules | Allows | Used for |
|---|---|---|
| `Rules::new` | no step in vain; where a snail's look matters, both looks | every search at first |
| `Rules::strict` | exactly the playback; the looks of snails are part of the state | when a solution found does not play back |
| `Rules::with_uncounted` | all a player can do | `--uncounted` |

- **Why not strict rules always?** They tell states apart by the looks of snails, which hardly ever matter. The
  first set allows at least as much, so its bounds hold for the strict one too. Only a solution it finds may fail to
  play back. Then `solve` keeps the bound and searches again by the strict rules.
- **How often that happens:** never yet in a room of the game, nor in about 9,600 random small rooms. A drawn room
  in the tests forces it: 2 moves by the first set, 6 by the strict one.
- **`verify` and `store::record` play the moves literally**, with nothing put in between. `improve` keeps a shorter
  solution only if it passes that. It also stores each gain at once now, so stopping it loses nothing.

## How it was checked

- **The game's playback code** ran all 111 stored solutions: all solved, each with the length we state. On the 67
  moves it refuses ten and ends unsolved, as the running game does.
- **Playback against play, in the game's code:** 236,000 random walks in random rooms, 2.0 million moves, 46,211
  rooms solved. No difference as long as nothing uncounted is done.
- **Strict rules against the literal port:** 60,000 random rooms with 14 million states, no difference. A mistake
  planted on purpose was found.
- **New tests:** a move and its playback in random rooms, also with shared cells; every stored solution literally;
  the drawn room above; and that what lies in `solutions/uncounted/` really needs more than its moves.

## Shorter solutions of long rooms

Before this, `improve` ran for some minutes on each of the longest rooms that are behind the record, and later on
Get the Keycard. Nine got shorter, and all play back:

| Room | Before | Now | Record |
|---|---|---|---|
| Torpedo Boat (32) | 710 | 696 | 463 |
| The Treasure Room (72) | 1,644 | 1,629 | 565 |
| Get the Password (89) | 1,175 | 1,170 | 683 |
| Pipe Puzzle (90) | 875 | 826 | 262 |
| Trash Bin (95) | 648 | 613 | 366 |
| Get the Keycard (107) | 234 | **231** | 231 |
| Enter the Lab (108) | 1,090 | 1,078 | 718 |
| Botany Division (109) | 1,907 | 1,887 | 995 |
| Genetics Division (110) | 2,125 | 2,123 | 1,006 |

Over the 109 rooms with all stars our solutions take 32,771 moves now, against 24,467 for the records.

## Open

- **The table of records** still has 72 for Compressed. It has to be fetched again.
- **Most rooms behind the record** have not had their turn with `improve`: 39 are longer than the record.
  (Done the same day: see [014](014-2026-12-22-improve-until-idle.md).)
