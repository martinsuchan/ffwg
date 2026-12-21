# 005 - The hall of fame lives again: Fish Fillets 2 Reborn

**Date:** 2026-12-21

[Fish Fillets 2 Reborn](https://ff2reborn.com/) is an unofficial fan site, new in December 2026. It
does not name its operator. What it offers:

- **The game in a browser.** It reads the pictures, sounds and rooms from the player's own copy of the
  game, so the site holds no game data. According to the site, the rules are the same as the original's
  down to the last detail.
- **The online services of the original game.** The game sent its results to a server that is gone, and
  its 2006 network library cannot talk to today's servers. The site explains how to swap in a current
  `libcurl.dll` and point the game to the site in the registry. Results can also come from the browser
  version.
- **The old hall of fame**, imported from the archived pages of `online.fish-fillets.com` (2007-2010),
  with the new results on top: [world results](https://ff2reborn.com/worldresults.php), per-room tables
  `roomstats.php?rid=1` to `112`, best players.

## What changed in our records

[ff2-best-results.csv](ff2-best-results.csv) and [.xlsx](ff2-best-results.xlsx) now take the record from
the site (read on 2026-12-21). The 2016 snapshot stays in `best_moves_2016` and `record_holder_2016`. New
columns: `record_date`, and `record_source`, which is `archive` for results from the original site and
`ff2reborn` for results sent to the new one.

All 112 rooms agree with the 2016 snapshot on stars, and every room with an old result on its count. Hendrek
has improved 8 rooms, all on 2026-12-06:

| Room | | 2016 | Now |
|---|---|---|---|
| 43 | Cool Flashlight | 222 | 221 |
| 54 | Get the Computer | 325 | 322 |
| 61 | The Bridge | 203 | 200 |
| 72 | The Treasure Room | 566 | 565 |
| 78 | Armory | 163 | 157 |
| 99 | The Eel Room | 405 | 403 |
| 104 | Submarine Dock | 459 | 449 |
| 109 | Botany Division | 997 | 995 |

Sum of the records: 26 072 moves, against 26 100 in 2016.

- **Holders of tied records.** The site sorts players with the same result by date and shows the
  first one. In 10 rooms with an old record that is a different name from the 2016 snapshot, which
  showed one name of several. `record_holder` now follows the site and comes with a date.
- **Hendrek's old results** show under his account without the site's `archiv` tag, so the tag does not
  tell old from new. The date does.
- **The site does not say that it checks the moves.** It stores counts of moves and stars, and shows
  neither the moves nor replays. The new records are claims, like the old ones were.

## What it means for our results

- **Armory (78):** our 157 moves, found by a weighted search, equal Hendrek's new record. It is not
  proven; the lower bound is 147. Our solution now counts as equal to the record, and no room is below
  the record any more.
- **Submarine Dock (104)** has a new record of 449, and we still have no solution with all stars there.
- None of the new records is in a room we proved, so none of them contradicts our rules.
- With the new records: 50 rooms proven, 10 equal to the record, 49 longer, 3 without a solution with all
  stars. Over the 109 rooms with all stars we need 33 338 moves, the records 24 467.
- Later the same day an exact search proved Armory's 157 moves shortest; see
  [006](006-2026-12-21-results-table-like-ff1.md). That makes 51 proven and 9 equal.

## Open

- Hendrek's account page and the best players page refused the automated request (HTTP 429); the
  ranking was not read.
- Our solutions are checked by our port of the rules only. Played in the original game they would be
  checked by the game itself, and the game could send them to the site. Whether to do that is the
  player's decision; Armory (78) is the first candidate.
