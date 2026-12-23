# 016 - `improve` leaves alone what failed before

**Date:** 2026-12-23

A comparison with the first game's `improve` ([solver/docs/057](../../solver/docs/057-2026-12-23-improve-ff1-and-ff2.md))
showed two places in ours where time went for nothing, and one bug.

## Changes

- **`straighten` stops early.** From each place it looks for ways to leave out ever longer stretches. Once three
  searches in a row have used up all their states, it now leaves the longer stretches from there alone. A pass that
  finds nothing is 2.3 to 2.5 times cheaper.
- **`straighten` remembers.** A stretch where it found nothing is searched again only with more states. It is known
  by its first and last state and its length. Strictly, the answer also depends on the rest of the solution, but that
  changes with every shuffle, so an exact memory would never be of use.
- **The memory lasts for one run.** It is not written to `windows/`, because it is no proof; the next run tries
  everything once more.
- **Bug: starts beside the first gave up too soon.** Where windows of the usual length were known to hold nothing, a
  start should go on with a longer one. A number overflowed, so only the very first start of the solution did that.
  What the files in `windows/` say stays true, so `WINDOWS_VERSION` stays 3.

## Measured

All from the solutions before the runs of [014](014-2026-12-22-improve-until-idle.md), on 3 threads.

- **How much was repeated.** In seven minutes, 83 % of 395,000 searches in room 23 and 87 % of 299,000 in room 31 were
  repeats of a failed one. Repeating them made neither solution shorter. Rooms 61 and 99 never came to a second
  round.
- **Old against new, 75 s, three seeds:**

| Room | Seed | Old | Its last gain | New | Its last gain |
|---|---|---|---|---|---|
| 54 | 1 | 509 | 75 s | 520 | 75 s |
| 54 | 2 | 527 | 75 s | 527 | 75 s |
| 54 | 3 | 511 | 75 s | 492 | 75 s |
| 61 | 1 | 469 | 16 s | 469 | 7 s |
| 61 | 2 | 469 | 15 s | 469 | 7 s |
| 61 | 3 | 469 | 15 s | 469 | 7 s |
| 88 | 1 | 539 | 75 s | 539 | 42 s |
| 88 | 2 | 521 | 75 s | 521 | 42 s |
| 88 | 3 | 539 | 75 s | 539 | 43 s |
| 99 | 1 | 447 | 20 s | 447 | 9 s |
| 99 | 2 | 445 | 75 s | 445 | 51 s |
| 99 | 3 | 445 | 34 s | 445 | 26 s |

- **Mostly the same length in 45 to 75 % of the time.** Room 54 was still falling when the time ran out; there old and
  new are each ahead once.
- **The bug fix alone made no difference** within a minute in six rooms.

## Ten rooms farthest from their records

`improve --idle 600`, one room after another, from the solutions of 014:

| Room | Before | Now | Record | Time |
|---|---|---|---|---|
| Genetics Division (110) | 2,117 | 2,111 | 1,006 | 16 min |
| The Treasure Room (72) | 1,601 | 1,382 | 565 | 2 h 19 min |
| Botany Division (109) | 1,887 | 1,832 | 995 | 44 min |
| Pipe Puzzle (90) | 812 | 812 | 262 | 10 min |
| Get the Password (89) | 1,170 | 1,169 | 683 | 18 min |
| Get the Aliens (80) | 1,288 | 1,286 | 818 | 15 min |
| Ice Houses (103) | 714 | 706 | 338 | 24 min |
| Enter the Lab (108) | 1,078 | 1,075 | 718 | 20 min |
| Seaweed Squishers (55) | 611 | 591 | 301 | 15 min |
| The Hatch (71) | 447 | 447 | 163 | 10 min |

- **314 moves fewer**, 219 of them in The Treasure Room, where most came from the weighted windows that move only the
  critters of the known solution. Rooms 55 and 109 had gained nothing in their runs before.
- **The gaps stay large.** All ten are still 1.5 to 3.1 times as long as the record, so what they lack is most likely
  another plan.
- **Smoothed and replayed.** 34,445 moves over all 112 rooms.

## The next ten

The same way:

| Room | Before | Now | Record | Time |
|---|---|---|---|---|
| Back to the Hatch (96) | 438 | 438 | 164 | 10 min |
| Trash Bin (95) | 613 | 607 | 366 | 10 min |
| Enter the UFO (73) | 521 | 513 | 283 | 16 min |
| Torpedo Boat (32) | 696 | 696 | 463 | 10 min |
| Zoology Division (111) | 780 | 780 | 573 | 10 min |
| Rescue the Seahorse (36) | 447 | 447 | 275 | 10 min |
| Shelby and Shelby (87) | 489 | 424 | 343 | 20 min |
| Get the Computer (54) | 466 | 456 | 322 | 19 min |
| Open Sesame (31) | 596 | 592 | 454 | 13 min |
| The Bridge (61) | 339 | 339 | 200 | 10 min |

- **93 moves fewer** in five rooms, 65 of them in Shelby and Shelby.
- **Smoothed and replayed.** Over all 112 rooms we need 34,352 moves, the records 26,072.
