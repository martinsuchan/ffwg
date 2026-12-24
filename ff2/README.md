# Fish Fillets 2 solver

Finds short solutions for the rooms of **Fish Fillets 2** (ALTAR Games, 2007; on Steam), proves
the shortest ones where it can, and compares them with the official hall of fame. It is a port of
the game's rules plus search, built along the lines of the solver for the first game in
[`solver/`](../solver/README.md).

**You need your own copy of the game.** Its rooms belong to the game and are not in this
repository. This is an unofficial fan project, not affiliated with the authors of the game.

- Results: [docs/ff2-results.csv](docs/ff2-results.csv), [docs/ff2-results.xlsx](docs/ff2-results.xlsx) and the
  [campaign map](docs/ff2-level-map.svg) with our moves next to the records
- Solutions: `solutions/<No>_<Room>.txt`
- How it works and how it was checked: [docs/](docs/README.md)

## Getting the rooms

Needs the installed game, Python 3 and `pip install pycryptodome openpyxl`.

```
python ff2/tools/extract_levels.py                # -> ff2/levels/, ignored by git
python ff2/tools/extract_solutions.py <profile>   # optional: solutions saved by the game
```

Both scripts only read the game's folder. Please do not publish what they write. Details:
[docs/002](docs/002-2026-12-20-level-extraction.md).

## Use

```
cd ff2/rust
cargo build --release
target\release\ff2solve solve 1-20 --time 60        # shortest solutions, or a lower bound
target\release\ff2solve solve 48 --layers            # is the known solution a shortest one? in little memory
target\release\ff2solve improve TheBridge --time 600   # shorten the best known solution
target\release\ff2solve improve 31-40 --idle 300     # each until 5 minutes bring nothing more
target\release\ff2solve verify                      # replay all stored solutions
target\release\ff2solve solve 86 --uncounted           # also what the game takes but cannot play back
target\release\ff2solve verify --forget-bounds      # the same, and set all bounds back to 0
target\release\ff2solve smooth                      # same moves in an order that is easier to follow
target\release\ff2solve moves                       # solutions as keys to press in the game
target\release\ff2solve info                        # rooms, critters, best known solutions
target\release\ff2solve play 11 --at 20             # draw a room after 20 moves of its solution
python ..\tools\render_results.py                   # ff2-results.csv, ff2-results.xlsx, ff2-level-map.svg
```

For long searches `scripts\build-ff2.ps1 -Pgo` builds `target\pgo\ff2solve.exe`, which is quicker by about
15 % by layers and 4 % by A*.
`scripts\prove-ff2.ps1` runs such searches, by layers or A*, one after another in a window of its own, until about 1 GB
of memory is free, and can be stopped and started again.

Rooms are given by name, number or range. `solve` and `improve` store what they find in
`solutions/` if it is better than what is there. Run `ff2solve` without arguments for all options.

Only solutions that the game can play back are searched for and stored. It stores the moves it counts and
nothing else, and the hall of fame gets the same. With `--uncounted` a solution may also need a crab's step in
vain or a snail turned by hand; those go to `solutions/uncounted/`.

`improve` keeps the windows it has searched in `windows/` (not in git), one file per room: those with
no shorter way, and those too large for the states it gave them. The next run skips them. A file made
for other rules, bounds or another version of the room is begun anew; `--forget-windows` does that by
hand, `--no-windows` does without.

`solve` has two exact searches, which look at the same states:

- **A\*** (the default) needs about 20 bytes per state. It raises the lower bound as it goes, so it leaves
  something behind when memory or time runs out.
- **By layers** (`--layers`) needs a few bytes per state and is quicker, but it only asks whether there is
  a solution within a given length: one move less than the best one known, or `--max-moves N`. Stopped
  early it says nothing. `--forget` lets it go on when the table of states is full. Details:
  [docs/008](docs/008-2026-12-21-search-by-layers.md).

## A solution file

```
room: 18 Blocked Pipes (BlockedPiping)
moves: 226
stars: 0 of 0
at least: 226 (proven: no shorter solution with all stars)
search: 85795420 expanded, 85795420 stored, 12.9 s, 1572661686 bytes, growth 1.0584
recorded: 2026-12-20

0RRRDDL 1LLU ...
```

`recorded` is the day the solution was first proven shortest, or else the day of the present bound.
`search` is what the search behind the bound took; `growth` is how many times more states each further
move cost near its end. The results table estimates from it what proving the rest would take. A search
by layers ends the line with `, by layers`.

`0RRRDDL 1LLU` means: critter 0 goes three times right, twice down and left, then critter 1 twice
left and up. Critters are numbered by species (small fish, big fish, small crab, big crab, seahorse,
turtle, snail) and by their order in the room within a species. For a snail, `L` and `R` are the two
senses of crawling. Turning on the spot costs nothing and is not written.

## Playing a solution in the game

`ff2solve moves` writes the solutions with all stars to `solutions/moves/` (not in git) as keys to
press, starting from a fresh or restarted room:

```
Level: 94 Memory Heap (174)
Keys: 1 = small fish, 7 = snail

small fish  🠉 🠉  🠊 🠊 🠊 🠊 🠊  🠊  🠋  ← 🠈
snail       → 🠊
```

A line begins with the critter to choose. The number key given for it at the top does that, whichever
was active before.
Every arrow is one press of an arrow key. A thin one only turns the critter, and
the game does not count it. Holding the key does the turn and the move at once. A wider
gap comes with each change of direction and after five equal arrows. Snails get the direction they
really crawl in at that moment, not the two senses of the solution files. Wait until everything has
stopped moving before the next key.

## Layout

```
docs/         log of the work, results, records of the hall of fame
tools/        extraction from the game, tables and map of the results (Python)
levels/       exported rooms and campaign map (not in git)
tests-data/   solutions from a player's profile (not in git, private)
solutions/    best solutions found; moves/ = the same as keys to press (not in git);
              uncounted/ = shorter ones the game takes but cannot play back
rust/         crate `ff2solve`: rules, searches, command line, tests
```
