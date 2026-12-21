# 001 - Fish Fillets 2: best results, solutions and solvers (research)

**Date:** 2026-12-20

Fish Fillets 2 (ALTAR Games, 2007) is the closed-source sequel by the original
authors: 112 rooms and 80 stars. This entry records what is still available online.

- **Hall of fame:** the official one is gone, but the Wayback Machine has all of it. Since December 2026
  the fan site [Fish Fillets 2 Reborn](https://ff2reborn.com/worldresults.php) carries it on, with new
  results; see [005](005-2026-12-21-ff2-reborn-hall-of-fame.md).
- **Solutions:** no archive of good move sequences found. One public player profile holds the moves of
  36 early rooms, none shorter than the records; a complete video walkthrough exists.
- **Solver:** none found.

## Data files

- [ff2-best-results.csv](ff2-best-results.csv)
- [ff2-best-results.xlsx](ff2-best-results.xlsx): the same data, plus totals and a notes sheet

One row per room. **Only results that collected every star in the room are listed.**

| Column | Meaning |
|---|---|
| `level`, `chapter`, `room` | Number (the site's `rid`), chapter and English name |
| `stars` | Stars available in the room; 0 in many rooms |
| `best_moves`, `record_holder`, `record_date` | World results of Fish Fillets 2 Reborn, read 2026-12-21 ([005](005-2026-12-21-ff2-reborn-hall-of-fame.md)); the holder is the first to reach the result |
| `record_source` | `archive` for a result from the original site, `ff2reborn` for one sent to the new site |
| `best_moves_2016`, `record_holder_2016` | Official world results on 2016-02-29 |
| `best_moves_2007_10` | Best all-star result on 2007-10-21 |
| `players_tied_2007_10` | Players who shared that result |
| `all_star_players_2007_10` | Players who solved the room with all its stars |

Total: 26 072 moves now, 26 100 in 2016, 26 461 in October 2007; 24 rooms improved between 2007 and
2016, 8 more in December 2026.

Two typos in the site's room names are corrected (`Meed Agent Flounder`, `The ??bercritter`).

## Official hall of fame

The game uploaded results to `online.fish-fillets.com`, which no longer works.
Useful snapshots:

- [World results, 2016-02-29](https://web.archive.org/web/20160229222410/http://online.fish-fillets.com/worldresults.php):
  the record for each room
- [Best players, 2015-11-21](https://web.archive.org/web/20151121193243/http://online.fish-fillets.com:80/bestplayers.php):
  1. pavlusa 26 100, 2. Jerry 26 115, 3. Hendrek 26 115
- [Room statistics, 2007-10-21](https://web.archive.org/web/20071021070829/http://online.fish-fillets.com:80/roomstats.php?rid=1):
  every player's result; `rid=1` to `rid=112` are all archived
- [Contest rules and winners, 2016-02-29](https://web.archive.org/web/20160229224418/http://online.fish-fillets.com/contests.php)

How to read the records:

- **Stars rank before moves.** A shorter solution with fewer stars does not beat the record.
- **They are not proven optimal.** They are the best results players uploaded.
- **They had settled by 2012.** [pavlusa's profile from 2012-01-26](https://web.archive.org/web/20120126200230/http://online.fish-fillets.com:80/profile.php?user=pavlusa)
  matches the 2016 record in all 112 rooms. They moved again only in December 2026, on the new fan
  site.
- **The record holder is one name of possibly several.** It was not always the first to get there: the
  new site's dates show another player earlier in 10 rooms.

No other unofficial hall of fame turned up. [Brian Raiter's archive](https://www.muppetlabs.com/~breadbox/fillets/)
covers only the first game and NG.

## Solutions

The archived official pages show move counts only, not the moves.

| Source | Content | Coverage |
|---|---|---|
| [Blue Camel, YouTube](https://www.youtube.com/@Lemacazul/playlists) | Video, 12 playlists | All 112 rooms (checked); the author states all stars |
| [Marek Lengyel, YouTube](https://www.youtube.com/@LenMarco) | Video, Czech room names | Not checked |
| [FF2 Walkthrough](https://sites.google.com/site/ff2walkthrough/home) by DougABoffey | Text, steps in prose, stars too | Incomplete by its own title; chapters 8 and 12 are placeholders |
| [Cyberly](https://www.cyberly.org/game-cheats/pc-walkthroughs/fish-fillets-2.html) | Copy of the same text | The same |
| [Steam guide](https://steamcommunity.com/sharedfiles/filedetails/?id=171415278) | Called "Complete Walkthrough" by [Home of the Underdogs](https://homeoftheunderdogs.net/game.php?id=5346) | Not read, Steam refused the automated request |
| [ymwsimon/fishfillets2](https://github.com/ymwsimon/fishfillets2) | A whole player profile: `stats.bin` and 24 `.f2s` saves, all with exact moves | 36 solved rooms, all among the first 38; a first pass through the game, often 2 to 5 times the record |

Whether the videos match the record move counts was not checked.

## Solvers

Searches of GitHub and the web found no solver for Fish Fillets 2. A private one cannot be ruled out.

`ffsolve` would need new physics. According to the text walkthrough, the sequel adds:

- crabs, snails, a turtle and a seahorse as playable characters
- seaweed, ice and radioactive material
- fish that can push objects while carrying them, and move down while supporting one

Level data is at least partly readable: [tpaukrt/FF2Missions](https://github.com/tpaukrt/FF2Missions)
(CC BY-SA 4.0) holds three custom missions as `room.txt` + `script.lua`. The
[Internet Archive](https://archive.org/details/fish-fillets-2-missions-and-campaigns)
has a pack of community missions and campaigns.

## Open

- Do the Blue Camel videos reach the record move counts?
- Does the Steam guide cover the rooms the text walkthrough lacks?

Answered since: a `.f2s` save holds the position of every item and the full list of moves from the start
of the room, in the notation of `stats.bin`.
