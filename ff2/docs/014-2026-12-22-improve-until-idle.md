# 014 - `improve` until it finds nothing more; 26 rooms shorter

**Date:** 2026-12-22

Every room behind the record has now had its turn with `improve`. 26 more got shorter, by 2,121 moves together. None
of them reached its record.

## A run that ends by itself

`improve --idle 300` goes on until five minutes pass without a gain; each gain starts the five minutes anew. With a
fixed time, rooms still falling were cut off and others ran for nothing. `--time` is then only an upper limit,
if given.

## Results

28 rooms ran until idle, in just under 4 hours. The three read off videos ([013](013-2026-12-22-solutions-from-video.md))
followed, in 53 minutes. Then the five farthest from the record got five fixed minutes more (72, 89, 90, 109, 110).

| Room | Before | Now | Record |
|---|---|---|---|
| Veterans of the Great War (28) | 317 | 311 | 298 |
| Open Sesame (31) | 604 | 596 | 454 |
| Rescue the Seahorse (36) | 451 | 447 | 275 |
| Junk (40) | 281 | 275 | 271 |
| Rescue the Snail (41) | 305 | 301 | 207 |
| Cool Flashlight (43) | 265 | 257 | 221 |
| The UFO (50) | 313 | 312 | 292 |
| Parked Too Close (51) | 218 | 214 | 207 |
| Get the Computer (54) | 529 | 466 | 322 |
| Rescue King Crab (57) | 382 | 371 | 249 |
| The Bridge (61) | 471 | 339 | 200 |
| The Hatch (71) | 471 | 447 | 163 |
| The Treasure Room (72) | 1,629 | 1,601 | 565 |
| Enter the UFO (73) | 531 | 521 | 283 |
| Get the Aliens (80), from a video | 1,598 | 1,288 | 818 |
| Heart (85) | 352 | 319 | 289 |
| Shelby and Shelby (87) | 497 | 489 | 343 |
| Tangled Pipes (88) | 543 | 433 | 314 |
| Pipe Puzzle (90) | 826 | 812 | 262 |
| The Bottle in the Bottle (92) | 335 | 315 | 269 |
| Back to the Hatch (96) | 456 | 438 | 164 |
| The Eel Room (99) | 455 | 445 | 403 |
| Ice Houses (103), from a video | 1,714 | 714 | 338 |
| Submarine Dock (104), from a video | 797 | 523 | 449 |
| Genetics Division (110) | 2,123 | 2,117 | 1,006 |
| The Übercritter (112) | 387 | 378 | 351 |

- **No gain:** 21, 23, 24, 39, 66, 76, 81, 89, 101 and 109.
- **All 114 stored solutions**, two bonus rooms included, solve their rooms in the game's own playback code, each
  with the length we state.
- **Over all 112 rooms** we need 34,759 moves, the records 26,072.

## Open

- **42 rooms are longer than the record.** Where the gap is large, as in 71, 96 and 110, the record most likely solves the
  room in another way. `improve` changes a known plan and seldom finds a new one.
- **Rooms 55, 79 and 111** had five minutes each before `--idle` and gained nothing. 95 and 108 were still
  falling when their time ran out, so they are worth another run.
