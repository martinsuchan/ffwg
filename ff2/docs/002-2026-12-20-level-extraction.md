# 002 - Rooms, campaign map and saved solutions from the installed game

**Date:** 2026-12-20

All 112 rooms of the campaign and six bonus rooms can be exported from an installed copy of
the game (checked with the Steam version). The exported files are the game's content: they
stay on your computer and git ignores them.

## How to export

Needs Python 3 and `pip install pycryptodome`.

```
python ff2/tools/extract_levels.py                  # -> ff2/levels/*.json and map.json
python ff2/tools/extract_solutions.py <profile>     # -> ff2/tests-data/profile-solutions.json
```

Both only read the game's folder. The default is Steam's
`C:\Program Files (x86)\Steam\steamapps\common\Fish Fillets 2`; pass another one as the first
argument of `extract_levels.py` or the second of `extract_solutions.py`. Work on a copy of your
profile if it is dear to you.

The packages and saves are encrypted. The tools take what they need from the game's own library
in your installation at run time. Neither keys nor offsets are in this repository.

## What was checked

- The campaign map and the game's table of rooms name the same 112 rooms.
- The number of stars in each room equals the one in the hall of fame
  ([001](001-2026-12-20-best-results-research.md)).
- 113 solutions stored by the game replay to the end in our port of the rules, with the same
  number of stars ([003](003-2026-12-20-rules.md)).

## A room

`levels/<Name>.json`:

| Field | Meaning |
|---|---|
| `name`, `number`, `title`, `titleCs`, `chapter` | File name in the game, number in the hall of fame, titles; a bonus room has no number and is called `Bonus_<Name>` |
| `width`, `height` | Size in cells |
| `waterLevel` | Row of the surface; the rows above it are air. `null`: all water |
| `goal` | `standard`: all critters leave; `get_out`: the marked objects leave; `move`: a marked object gets moved; `get_on_place`: the marked objects stand inside `goalCells` |
| `maxMoves` | Move limit; only room 112 has one (400) |
| `objects` | See below; the order matters, since it numbers the critters |

An object:

| Field | Meaning |
|---|---|
| `kind` | `wall`, `item` or `critter` |
| `weight` | `static`, `normal`, `heavy`, `floating` (ice), `neutral` (hovers in water), `swim` (fish), `none` (a star) |
| `x`, `y`, `shape` | Top left corner and filled cells (`X`) |
| `critter`, `look`, `stick` | Species, direction it faces, side a snail holds on to |
| `dangerous` | Touching it is deadly |
| `beams` | Deadly beams: cell inside the object and direction |
| `goal` | Marked for the goal |

The seven species: small fish (3×1), big fish (4×2), small crab (2×1), big crab (3×2),
seahorse (1×2), sea turtle (5×3) and snail (1×1). A room has one to eight critters.

The numbers follow the order of the game's table of rooms. Chapter VR (86 to 94) is the exception:
the hall of fame orders it differently, so the tool holds that order. It was matched by titles, stars
and lengths of the records.

## The campaign

`levels/map.json` lists the 12 chapters with their rooms. Progress works like this:

- A room opens when the one before it in its chain (`after`) is solved. Chains branch.
- Solving certain rooms opens a lock of another chapter (`unlocks`). A chapter opens when **all** its
  locks (`locks`) are open. The hint texts in the game say the same.
- Stars are not needed to get on. They open the bonus content and earn a joker that skips a room.

`python ff2/tools/render_results.py` draws it, with the results: [ff2-level-map.svg](ff2-level-map.svg).

## Saved solutions

A profile keeps one solution for each room: the last one that the game took for the best. Each move
is one character, `'!' + 5 * critter + direction` with directions 1 left, 2 right, 3 up, 4 down.
Critters are numbered by species in the order listed above, and by their order in the room within a
species. Our text form of the same is `0LLU 1RRD`: critter 0 left, left, up, then critter 1 right,
right, down.

The profile also stores the most stars ever collected in a room. The stored solution can have fewer:
only its own count says how many it collects.

## Saved positions

*Added 2026-12-21.* The game keeps the save slots of a room in `Profiles/<profile>/Saves/`, one file per
slot: `<number of the room>_<slot, four digits>.f2s`. The number is a hash of the campaign and the room.
The game finds the slots by listing the folder, and a new save gets the highest slot number plus one.

A file is a version text of 10 bytes, then a block encrypted as the other files. Inside, one value per line:

1. The clock of the room, then the state and the variables of its script.
2. Every object in the order of the room: weight, whether it is still in the room, position, picture and
   animation. Critters end with the direction they look in, the side a snail holds on to, and whether they
   are dead.
3. The active critter, the stars collected, the number of moves, and the moves in the same characters as
   in a saved solution.

**Loading does not replay the moves.** The game takes the stored positions, and the count and the moves as
they are. So a save shows what the game had reached only if the game wrote it: a made-up one would be
taken as well.

Read this way, 184 of 208 real saves agree with our port in every field. In 12 a critter looks the other
way, because turning on the spot is not recorded, or a fish has another value in the field for the grip,
which it does not use. The other 12 have another number of objects: they are from other missions, matched
to the wrong room.
