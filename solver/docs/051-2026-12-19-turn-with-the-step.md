# 051 — The layer search stores no state for a turn

## Why

elevator1 within 200 moves, its known length, needed 21–24 GB with the search of docs/050.
The laptop has about 20 GB to give. A fish's facing is part of a state, so the same places
are stored up to four times, once for each way the two fish can face.

## The rule

1. **A turn is made with the step after it.** The two are one *leap*, which costs two moves.
   A turn alone is no state.
2. **A state is dropped if an earlier one gets there as soon by turning its fish**: the same
   places, found at least as many moves earlier as there are fish that face the other way.

It is not enough to remember the places and keep whichever facing came first. With both fish
turned, two states can be equally early and neither is any use to the other:

> Ten steps and no turn, both fish end up facing right. Eight steps and two turns, both end up
> facing left, at the same places. If both now have to go left, the first needs two moves more.

So both are kept. That is rare (0.13 % of the places in elevator1 within 142 moves), and a
search for a level where the simple rule really gives a longer solution found none in 6,139
random rooms with two fish. But nothing says that there is none, so a proof cannot rest on it.

## Why it loses nothing

- **Facing matters to nothing but that fish's own left and right** (docs/028), and in a
  settled room a turn changes nothing else. So a turn can wait until the fish's next step to
  that side. A turn with no such step after it is a move wasted.
- **Claim:** for every state `s` on a shortest solution made of steps and leaps, some stored
  state `t` has the same places and `g(t) + turns(t, s) <= g(s)`, where `turns` counts the fish
  that face differently. It holds for the start. If it holds for `s`, make the next step of
  the solution from `t`. A fish that has to turn for it in `t` but not in `s` is one that
  `turns(t, s)` counted, and after the step it counts no more. So the claim holds for the state
  after the step too, and if that state is dropped for another one, for that one.
- The bound does not get in the way: `t` can be solved in `turns(t, s)` moves more than `s`, so
  an admissible estimate never drops it.

**Which layer a state is from need not be known**, only whether it is from the one being
filled. Every step moves one fish by one cell, so two ways to the same places differ by an
even number of steps, and by as many turns, odd or even, as there are fish facing differently:

| fish facing differently | moves apart | an older state |
|---|---|---|
| one | odd, at least 1 | always gets there as soon |
| two | even | always, if it is older at all: then by 2 or more |

A fish that is gone has no place left to count steps by, but then only one is left to turn,
and any older state is at least one move older. The search checks the premise at every step
and panics if a fish moved by anything but one cell.

## What changed

Rust only, `layer_search`; A\* and the C# tree are untouched.

- **`number.rs`**: the facings are the lowest bits of a state's number, one per fish. Places
  are counted without them. A fish that is gone faces one way only. At most two fish, and all
  of them must have to stay alive; only windoze is left out, as before.
- **`table.rs`**: numbers that differ only in those bits are *kin* and share a line. A line's
  first 16 bits also hold the layer of its last key, modulo 32, and how many keys are older.
  Keys are added in the order of the layers, so that tells which ones are from the layer being
  filled. Every 24 layers all lines are brought up to date, so that no layer is taken for the
  one 32 before it.
- **`mod.rs`**: steps go to the next layer. What a leap reaches belongs in the one after it,
  so it waits in a list for a round, unless the table knows it already. Both are made while a
  state is loaded once.
- **The path**: a leap can pass over the middle layer, so the tags name states of the middle
  layer and of the one before it.
- **`stuck_detector.rs`**: the layer search lets the cache of the stuck-item rule grow to a
  quarter of the free memory, at most 4 GB; a table that has to grow comes first. See below.
- **`--table-layouts N`**: item layouts to make the table of `--table` for. The default was
  measured on hanoi and is too few for elevator1.

The number of states no longer depends on the threads, with or without the reversal rule:
what that rule skips leads back to a stored state and would be dropped anyway.

## Results

**elevator1, elk and cellar are solved and proven shortest.** The search found solutions of
its own (appendix), as long as Pavel Danihelka's records and different from the bundled ones.
Nothing shorter exists, so the records are optimal. 26 levels are proven now.

| level | moves | states | item layouts | memory | time | options |
|---|---|---|---|---|---|---|
| elevator1 | 200 | 1.813 G | 4.94 M | 8.7 GB | 386 s | `--memory 15 --table 8 --table-layouts 7800000` |
| elk | 257 | 1.746 G | 0.51 M | 8.4 GB | 263 s | `--memory 15 --table 8` |
| cellar | 375 | 4.178 G | 7.65 M | 14.0 GB | 774 s | `--memory 16 --table 12 --table-layouts 13000000` |

elevator1 ran before the verdict cache was changed (below). cellar grew by 6.6 % per move up to
a bound of 345 and by 5.0 to 5.3 % after it, so an estimate from the lower bounds alone gave
6.5 G states, half as many again as it took. A run with the bound 370 (3.222 G states, 594 s)
came first, to see whether 375 would fit.

| search | states before | now | | time before | now |
|---|---|---|---|---|---|
| elevator1, bound 156 | 418.2 M | 112.4 M | 3.7x | 70.9 s | 22.2 s |
| elevator1, bound 170 | 1,171.6 M | 312.2 M | 3.8x | 219.9 s | 63.2 s |
| rotate, bound 200 | 363.1 M | 93.5 M | 3.9x | 40.6 s | 14.9 s |
| society, bound 100 | 109.6 M | 33.0 M | 3.3x | 17.0 s | 7.1 s |

It is not quite 4x, as some ways of facing are out of reach or too late anyway.

### corals: at least 172 moves

How far it gets on a level that stays out of reach. The record is 242, our best 252, and
A\* had shown at least 142.

| bound | states | growth per move | item layouts | time |
|---|---|---|---|---|
| 130 | 52.6 M | | 0.07 M | 7 s |
| 140 | 184.1 M | 13.3 % | 0.30 M | 29 s |
| 147 | 362.3 M | 10.2 % | 0.65 M | 66 s |
| 160 | 1.455 G | 11.3 % | 2.99 M | 303 s |
| 170 | 3.385 G | 8.8 % | 7.18 M | 776 s |
| 171 | 3.385 G | 0 | 7.18 M | 804 s |

No solution within 171 moves exists. An odd bound has exactly the states of the even one below
it here (140 and 141 too), so the last move was for free. The run to 170 held about 15 GB at
most, 5 GB of it lists: the middle layers kept for the path are close to the largest ones
here. The laptop might manage 173. At 8.8 % a bound of 242 means over 1 T states and several
TB; A\*'s growth gave 10 PB.

### bathroom: at least 86 moves

The record and our best are 90, and A\* had shown at least 76. 26 items.

| bound | states | item layouts | time |
|---|---|---|---|
| 72 | 42.1 M | 0.98 M | 17 s |
| 74 | 95.5 M | 2.06 M | 42 s |
| 76 | 207.2 M | 4.15 M | 100 s |
| 78 | 431.3 M | 8.05 M | 273 s |
| 83 | 1.806 G | 28.9 M | 1,671 s |
| 85 | 3.399 G | 51.4 M | 3,691 s |

**Odd bounds are cheap here, even ones are not.** From 71 to 78, an odd bound has 9-11 % more
states than the even one below it, and an even one 91-115 % more than the odd one below. Over
two moves the growth falls slowly, from 54 % a move (71 to 73) to 37 % (83 to 85). So compare
bounds of the same parity, and choose the one whose next step is the expensive one.

To prove 90 takes the bound 89: 10-12 G states by that growth, about 45-50 GB.

Within 86 moves, some 5.7 G states, it ran out of memory (16.7 GB) in move 52, after 1.77 G. The
table, 10 GB, had room to spare. The rest went to the lists: 263 M states were stored and not
yet expanded, at 12 bytes each, then come what the leaps reach, the two middle layers and
34 M item layouts. The faster the states grow, the larger a share of them is in the lists.

The stuck-item rule stays on here: without it there are 8-9 % more states and 18 % more
layouts, in 20-25 % less time.

### cabin2: at least 308 moves

The record and our best are 383, and A\* had shown at least 220. 8 items.

| bound | states | growth per move | item layouts | time |
|---|---|---|---|---|
| 180 | 16.9 M | | 0.02 M | 3 s |
| 200, 201 | 57.0 M | 6.3 % | 0.05 M | 9 s |
| 220 | 143.9 M | 4.7 % | 0.09 M | 24 s |
| 261 | 296.8 M | 1.8 % | 0.27 M | 59 s |
| 281 | 759.9 M | 4.8 % | 1.04 M | 182 s |
| 291 | 1.501 G | 7.0 % | 1.93 M | 335 s |
| 307 | 4.088 G | 6.5 % | 4.56 M | 1,517 s |

Growth can go up again. By the 1.8 % a move up to 261, the bound 383 would have taken 2.6 G
states. Then new item layouts came within reach, and a run within 321 moves had 4.6 G states
in move 236, when it was stopped by hand. So measure close to the bound, not far below it.
Odd bounds are free here as well. At 6.5 % the record is some 400 G states away.

### broom: at least 186 moves

The record and our best are 193, and A\* had shown at least 144. 11 items.

| bound | states | growth per move | item layouts | memory | time |
|---|---|---|---|---|---|
| 120, 121 | 27.2 M, 27.3 M | | 0.01 M | | 4 s |
| 140 | 192.5 M | 10.3 % | 0.06 M | | 27 s |
| 159 | 898.2 M | 8.4 % | 0.25 M | 5.4 GB | 124 s |
| 179 | 3.811 G | 7.5 % | 0.97 M | 14.3 GB | 576 s |
| 185 | 5.606 G | 6.6 % | 1.38 M | 15.4 GB | 877 s |

Growth falls all the way here, and odd bounds are free once more. The proof needs the bound
192: some 9 G states by the last growth, which is about 25 GB and half an hour. The laptop
has about 20 GB to give, so this is the open level closest to its proof.

### steel and the verdict cache

steel within 184 moves was slower than before at first: 378 s against 231 s. Nearly all of it
went into the stuck-item rule. The cache of its verdicts was dropped whenever it reached
256 MB, which is 37 thousand item layouts of steel. So in 45 s the rule made 8.8 M analyses
for 188 thousand layouts. With the larger cache the same search takes **53 s**, and has the
same 150,732,911 states. Only the speed depends on the cache. A\* keeps the old limit.

## How it is checked

- **Every layer, state by state** (`tests/layer_search.rs`): a plain search applies the rule as
  it is written above, another one stores every state with its facings. The states
  of the layer search are exactly those of the first, and exactly those of the second that no
  other state gets to as soon. No state of a shortest solution is lost. All micro-levels
  and five levels of the game, 1 to 6 threads, tables that grow or overflow.
- **Rooms where only the facing decides** (the same file), each with the fish facing left and
  right. With one block in the way, the shorter way round is the one the fish already faces.
  With two blocks and a narrow gap between them, the shortest solution has exactly one turn,
  either way; the one that starts with a turn has two, and is one move longer.
- **The check notices faults.** Five were put in on purpose: the simple rule, no leaps, the
  two middle layers mixed up, a leap counted as one move, and no refresh of old lines. The
  tests caught each, the last one by the table's unit test only.
- **The verdict cache** (`tests/stuck_detection.rs`): one that holds nothing gives the same
  verdicts.
- **Proven levels again**, with the same lengths: cabin1, duckie, viking1, rotate, society,
  music and steel. That was before leaps and steps were made in one go; cabin1, society,
  steel (184) and rotate (200) ran once more after it.
- The three new solutions replay to *Solved* in Rust and in C#.

## Open

- **broom** (193) needed about 25 GB this way. docs/053 proved it in 14.
- **bathroom** (90) needs 45-50 GB and some hours.
- corals and the rest stay far out of reach. reef does not: see docs/053.
- A run that only has to show that nothing shorter exists needs neither the middle layers
  nor the tags. Without them corals would have taken some 2 GB less, and the lists of
  bathroom 8 bytes per state instead of 12.
- A\* could use the rule and the larger cache too.

## Appendix: the solutions found

Smoothed (docs/031), as they are in `solutions/`: the same lengths, fewer fish switches.

elevator1, 200 moves:

```
RRRRRDDDDDDRRRRRUUUUUUUUdddddlllllllllllllllllllllldrrrrUUUUUUUUUUUUUULLrrrruLLLRRRRRRRRRRRRDDDDDDDDDDDDDDDDDDLLLLLLUUUUUUUUUUUUUUUUUUUUURRRRRlluuuuuuuuuuuuuuuuuuuuuurrrrruuulllllllllllllllRRRRRRRRRUR
```

elk, 257 moves:

```
rrurrrrrrllldrrrurrrrrrrrrrddddddlllllllllddddddddrrrrrrrrruuLLUUrrrrrrrrrdDlllldllllllllRRLDDDDDLLLLLLlllllluuuuuuuuLLLLLLLLUULLUUUUUrrrrrrrrruuuuuuuuuuuulllllllllllllllllllldddddddldrrURRRRRRURRRRUUUUULLLLLLLLLLLLLLllLULrrrrrrrllllllDLLLLLUUUUUUUuuuuuuuuu
```

cellar, 375 moves:

```
UUUULLLrrrruuuruullulrrdllulrrURRRRRRURRLLLLLDDDDLLdrrrrrrrrrrrrrrrrrdddrrdllllullllllrUUURRRRRURRRrdruRRdruRdruRDdRRDRRRRRRRRDRRRRRUUUUURUUUUUUULLLUUUULLLrrurrrrrrrrruuuuuuuuuuuulluuurrrrrrdULLRRRURRRRRRDLLLUUuulluuuullluUlRRRRUURRdluuuUUULLLLLLLdlllllllllllllllllldddddrrrrrrrrdddddddLDLLLLLULULLLLLLLLLDLDDLLDDDDDRRRRRRRRRDDDDDDLLLLLDLLLLLLLLLLLDDDDLLllllllllllllllldddlll
```
