# 055 — Distance maps that item layouts share

## Why

The stuck-item rule keeps a verdict for every item layout: which way out each fish still has,
with everything stuck counted as wall (docs/020, docs/021). One took 8-10 KB. Once the memory
for them was full, all were dropped and worked out again, which cost reactor three quarters of
its speed (docs/054), and steel before it (docs/051).

## Most maps are the same

A map depends on the cells that are stuck and on nothing else. Moving an item that is not stuck
changes the layout but not the map. Counted in the first minute of a search:

| level | layouts with a map | different maps |
|---|---|---|
| steel | 433,256 | 1,215 |
| bathroom | 160,422 | 8 |
| reactor | 154,977 | 12,549 |
| cabin2 | 74,722 | 19 |
| reef | 64,769 | 170 |
| hanoi | 43,773 | 2 |
| corals, broom | 581 | 4 |

## What changed

- **A map is stored once.** It is found by its stuck cells. Nothing has to be worked out when
  it is there already, so a new layout is cheaper too.
- **A layout remembers the number of its map,** some 170 bytes with the key. Maps are never
  moved or dropped, so reading one takes neither a lock nor a reference count. They get at
  most half of the cache, and 512 MB. A layout whose map came too late keeps it itself.
- **A map has entries only where the fish fits** among the walls: 3 KB instead of 10.3 on
  reactor.
- **Only what was not asked for goes.** Each of the 64 parts of the cache has two generations.
  When the young one is full, the old one is dropped and the young one becomes the old one. A
  layout that is asked for returns to the young. No thread has to wait for the others.
- The limit now counts what a layout takes besides its map, which it did not before.

This is in both searches. A\* keeps its 256 MB.

## Results

The same searches before and after, one at a time:

| search | before | after |
|---|---|---|
| reactor within 142 | 4,069 s | **814 s** |
| the same, expanded in 240 s | 0.97 G | 1.25 G, and no longer slowing down |
| reactor within 130 | 184 s | 177 s |
| steel within 184 | 72 s | 49 s |
| bathroom within 85, expanded in 100 s | 168 M | 192 M |
| A\* on steel, 6 M states | 2.3 s | 2.1 s |

States and item layouts are the same to the last one: 1,044,661,326 and 160,185 for reactor
within 130, 150,732,911 and 505,567 for steel. Within 142 reactor has 565,636 layouts both times;
its states differ by 0.006 %, as `--forget` counts some of them again. `results.csv` keeps the first
of the two runs, since the bound is the same.

## How it is checked

- **Against a calculation without any cache** (`tests/stuck_detection.rs`): in every state that
  can be reached in every micro-level, the estimate equals that of `RelaxedDistance` with the
  stuck cells as wall. With caches of 256 MB, 64 KB and 0 bytes, none of which may exceed its
  limit.
- Unit tests of the two generations and of the shared maps.
- **The tests notice faults.** Six were put in on purpose in a copy: the facings swapped, the
  second fish reading the first one's distances, maps shared by too little, stuck cells that do
  not block, layouts in use dropped, and the limit ignored. Each was caught.

## Open

- bathroom gained little. It has 4.7 million layouts after 100 s, and most of them are new, so
  every one has to be analysed once.
- reactor stays out of reach: the lists, not the verdicts, need the memory (docs/054).
