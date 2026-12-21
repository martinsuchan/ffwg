# 056 — Levels numbered as in the hall of fame

## Why

The levels had no fixed number. The game's sources know only the order in which `worldmap.lua`
declares them, and the results table followed the map's branches. The hall of fame
(https://fillets.sourceforge.net/halloffame.php) does number them, and players know it. That order is
now the reference.

## What changed

- **`docs/results.*` is now `docs/ff1-results.*`**, next to `ff2/docs/ff2-results.*` of the second game.
  The `.bak`, `.tmp` and lock files follow (`docs/.gitignore`). Older entries keep the old name.
- **A new first column, `number`** (`#` in the workbook): 1–70 are the original game, 71–81 the levels
  players added (hanoi to redhat). The rows are in that order. A derived level (`hanoi-simple`) follows
  the one it comes from; `ending` and `windoze-bonus` have no number and come last.
- **Where the number comes from.** `docs/worldfame.lua` lists the levels in the page's order: a level's
  number is the place of its first `node_bestSolution` line. Rust reads it in
  `Corpus::hall_of_fame_numbers`, C# in `Corpus.HallOfFameNumbers`; a test pins both, plus the
  numbering in the results file.
- **`docs/worldfame.lua` matches the page again.** Five records had changed:

  | level | before | now |
  |---|---|---|
  | turtle (37) | 620 Zmiter Nikitin | 618 Martin Suchan |
  | barrel (44) | 1223 | 1195 |
  | corridor (56) | 523 Amic Frouvelle | 521 Martin Suchan |
  | propulsion (58) | 1962 | 1940 |
  | hole (76) | 459 Masaaki Irie | 439 Martin Suchan |

  All 81 entries now equal the page, and levels 1–70 add up to 26,696 moves, the page's total.
- **The map is `docs/ff1-level-map.svg`** (before: `level-map.svg`). Each name carries its number. The
  START, RECORD and ENDING tags moved to a pill on the box's top edge, so they no longer cover a
  longer name.

## Checks

- `scripts\build-solver-rs.ps1`: all tests pass, `verify --all` 82/82. `scripts\build-solver.ps1`:
  1,676 passed, 1 skipped.
- `results --rebuild`: apart from `number`, only `best` and `bestAuthor` of the five levels above
  changed. In `window-results.xlsx` only the same five hall-of-fame values changed.

## Open

- `report/data.js` keeps its own order and the original records (commit a475542); it is not
  renumbered.
