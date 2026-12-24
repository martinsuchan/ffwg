# 059 — magnet proven by layers (2026-12-23)

**magnet (53) is proven: Josef Peterka's 408 moves are the shortest.** No solution within 407 moves: 849.5 M states,
33,022 item layouts, 215 s, 4.1 GB. That makes 29 levels.

## How it was found

Plain A\* once more on three open levels, with `--memory max`. Two of their runs were older than docs/047 and had
taken 32 to 44 bytes per state:

| level | best known | at least, before | now | expanded | time |
|---|---|---|---|---|---|
| magnet | 408 | 169 | 213 | 1,058 M | 668 s |
| tetris | 134 | 84 | 86 | 672 M | 800 s |
| cave | 186 | 138 | 138 | 797 M | 559 s |

On magnet the new states per move did not grow without end. They fell again:

| f | 137–145 | 161–169 | 177–185 | 193–201 | 201–209 |
|---|---|---|---|---|---|
| expanded per move, million | 9.8 | 10.1 | 15.3 | 12.5 | 8.6 |

So the search by layers was run up to the full length. It took fewer states for all 407 moves than A\* for 213,
as it leaves out states that differ only by turns.

```
ffsolve-rs solve magnet --layers --memory max
```

## What it says about the estimates

By the growth in the results table (1.032 per move at the bound 169) the proof would have taken some 900 billion states,
a thousand times too many. A level with few items has only so many layouts, and the growth ends once most are
reached. The growth at the end of an A\* run says nothing about that; the states per move over the whole run do.

## Four more levels, over night

Slow growth and only an old A\* run: these four were searched by layers for their full length, with
`--memory max --table 12 --table-layouts 20000000 --forget --seconds 3600`. All ran out of memory, none is a second magnet:

| level | best known | at least, A\* | layers without a solution, so at least | expanded | item layouts | time |
|---|---|---|---|---|---|---|
| airplane | 235 | 102 | 154 | 8.4 G | 8.7 M | 60 min |
| keys | 281 | 111 | 150 | 4.4 G | 41.0 M | 22 min |
| creatures | 447 | 219 | 270 | 11.7 G | 3.7 M | 34 min |
| warcraft | 573 | 211 | 345 | 10.0 G | 29.8 M | 30 min |

- **The layers of airplane, keys and creatures grow to the end**, by about 3 to 4 % per move.
- **warcraft's fell, and then rose again**: 50 M states per layer around move 225, 14 M around 295, 41 M around 320 and more
  after that. A shrinking layer is therefore no promise; something opens there after some 300 moves.
- **These bounds are not in the results table.** It takes only searches by layers that came to their end. The same
  search with `--bound` one lower than the number above would, in fewer states.

## Open

- Bounds of the four levels above, by searches that end.
- **reef** (169, at least 152) is the best candidate left: some 16 G states (docs/053), against the 11.7 G that just fitted for
  creatures. bathroom (90, at least 86) needs 45-50 GB (docs/051).
- `report/` still says 28 proven levels, and has the old lengths of map and redhat.
