# 036 — corals by reasoning: the 252 reference is locally forced (2026-12-07)

`corals` (28x25, 5 items) is bundled at 252. The world fame list (`worldfame.lua`) has 242
(David Glass). Every search tool had stalled on it:

- `solve` A* stopped at the node limit with bound 134.
- `--layouts` ran 500 s and reached f=114; `--macro` ran 800 s and reached f=116.
- `--work 3` stopped at 80M nodes without a solution.
- The window optimiser found nothing in windows 8–148 (`window-results.csv`).

This session tried the other way round. It worked out the level by hand, as a player would.
It then decided which parts of the reference are forced, and used small searches built for
the purpose only to prove or refute single claims.

**Result: no shorter solution was found.**

- From move 108 to the end, the reference is optimal (A* proof).
- Its lift phase (moves 90–129) is optimal (A* proof).
- Every other plan I could build is either impossible under the rules or no shorter.

The 242 is still unexplained (see "Open").

## The level

Coordinates are `(x,y)` of a model's box, y growing down.

- **Exit:** bottom left (x=0, rows 21–22). The only way there is past column x=13 in rows
  16–22.
- **Plug C:** heavy, a 7-tall column at x=13 plus an overhang cell at (14,yc). At start it
  settles to yc=16 and fills that column. The big fish (4x2) needs `yc ≤ 12` to pass under
  it in rows 19–20; the small fish (3x1) needs `yc ≤ 14`.
- **The way down:** the "chimney" (x 14–18, rows 12–17) is the only way from the upper
  room to the "pocket" (rows 15–17, x ≥ 14). The pocket leads to the right shaft (x 22–25,
  row 18) and the lower corridor. The ledge (row 14, x ≥ 19) closes everything else. The hole
  under C (row 18, x 13–15) is 3 wide: the small fish passes it, the big fish never does.
- **Light items:**
  - A (20,8): 3x6 hook shape, on the ledge.
  - B (9,8): 3x5.
  - D (6,13): a 6x5 table, bottom left.
  - E (6,5): 2x1, on a wall stub.
- **Fish:** small at (15,6) facing left, big at (9,5) facing right.

## How the reference works

| moves | fish | what it does |
|---|---|---|
| 0–13 | small | pushes A left once, which makes room for the big fish right of A |
| 14–38, 54–90 | small | pushes E off its stub onto B, pushes E+B right (B onto C's top at (13,11), E onto D's corner (11,12)), enters the pocket by the chimney |
| 38–54 | big | to (22,7), turn |
| 90–94 | big | three more pushes: A hangs on the ledge at (17,9), then falls to the chimney floor (16,12) |
| 94–115 | big | walks to (10,10), pushes B twice: B falls into the chimney and shoves A right; walks back to (19,10) |
| 115–118 | small | `llu`: pushes A and B left, lifts both by one: A (16,11), B (14,13) |
| 118–129 | big | `DDLL` to (18,12) under A's hook, then lifts seven times: fish → A → B → C, C to yc=9 |
| 129–153 | small | walks left in row 16 under C, pushes D left (E drops to (11,17)), pushes E to (12,17), walks back |
| 153–155 | big | `RR` lets go: C drops onto E (yc=10); A and B fall into the chimney: A (16,12), B (14,14) |
| 155–196 | both | clean-up: C, A, B and E pushed left until the chimney is free for the big fish and the hole for the small fish |
| 196–252 | both | exits: big fish 43 moves via the shaft, small fish 13 via the hole |

The small fish makes 128 moves and the big fish 124. The walls-only exit distances from the
start are 30 and 51, so 171 moves go to item work.

## Tools (scratch, not in the repo)

**`fftrace`** is a console app that references `FishFillets.Physics`.

- `trace` replays a move string and prints boards at chosen moves, or after every item
  move.
- `search` runs A* from any prefix of moves to a goal predicate. The language is
  space-separated terms: `M@x,y`, `M.y<=v` (`<= >= = != < >`), `M.out`, `M.left`,
  `solved`, and `!` for negation.
  - The bound is the small fish's walls-only distance plus max(big fish's walls-only distance,
    lifts still needed for a `heavy.y<=v` term).
  - It uses a bucket queue and packs each model into 13 bits (11-bit position, 2 flag bits),
    so a state is a 128-bit key. That costs about 50 bytes a state: 337M states in 12.7 GB.

**`jacks.py`** enumerates "jacks", the push-up chains from a big-fish position to C's
overhang. It covers a direct chain or one middle item, from A, B, D and E, at a given C
height.

## Proofs

**Tail searches** run from the reference's state after k moves to `solved`:

| from move | optimal rest | total | expansions |
|---|---|---|---|
| 155 | 97 | 252 | 0.36M |
| 129 | 123 | 252 | 18.7M |
| 128 | 124 | 252 | 20.6M |
| 122 | 130 | 252 | 24.4M |
| 116 | 136 | 252 | 34.8M |
| 108 | 144 | 252 | 49.1M |
| 94 | — | — | node limit 250M at f=123 (bound 217), 1384 s |

These settle the whole back half: every release variant, every clean-up order, a sixth lift
instead of a seventh, and the small fish exiting by the shaft. None of them helps once the
state at move 108 is reached.

**Milestone searches:**

- From move 90 to `C.y<=9` the optimum is 39 moves, the same as the reference (7.5M
  expansions, 29 s). From move 74 to `C.y<=15` the search reached f=40 of the reference's 49
  before it was stopped.
- Small fish alone, with the big fish first parked at (19,2): the reference's targets need
  74 small-fish moves, exactly what the reference spends.

## Why the plan is forced

Each step follows from the ones before it.

1. **C must end at yc=10 on E at (12–13,17).**
   - The big fish needs yc ≤ 12.
   - C rests only on its column bottom or its overhang. The only cell that can hold it at a
     useful height is a 2-wide item on the floor right of x=12, and that is E.
   - No position of A, B or D under the overhang is stable at yc ≤ 12 without blocking the
     chimney or the corridor.
   - Between the first lift and the prop, nothing but the big fish (through a chain) can
     hold C. A small fish under C dies by the stress rule unless C also rests on a wall chain.
2. **One jack for the whole lift, from (18,12).**
   - At yc=16 the only workable jacks are A+B in either order, with the big fish at (18,12).
     `jacks.py` also lists A+D with the big fish at (14,10) or (19–21,11). D cannot get there
     from the far left, and its base would have to slide into A's hook from inside the ledge.
   - Since C can't be put down in between, the jack can't be swapped mid-lift. That rules
     out several jacks that only work higher up:
     - the big fish straight under the overhang (needs yc ≤ 15);
     - B or A pushed up from inside the chimney or the pocket (needs yc ≤ 14);
     - D as a lever (needs yc ≤ 15).
   - It also rules out a lift that ends with the big fish next to C's column, ready to push
     it left onto the floor at yc=11. The fish would have had to start in rows 17–18.
3. **The small fish must be in the pocket before A falls.**
   - A on the chimney floor has its hook at (18,12). The big fish fits under the hook only
     if A is one cell higher. Something must lift A from (18,17): only a fish in the pocket
     can be there.
   - The alternative riser is E at (16–17,17). But then E can never reach the prop place:
     it would have to cross the 3-wide hole.
   - Once A lies in the chimney, the small fish can't get past it.
4. **B goes in after A, pushed from the left by the big fish.**
   - If B is in the chimney first, A lands on B's arm at (16,7).
   - B on C's overhang at (14,11) lets A fall past it, but then it blocks the small fish's
     descent.
   - So the last push on B comes from the left after A has fallen. The small fish is already
     shut in the pocket, so the big fish has to walk over: that walk costs 25 moves.
5. **The jack debris always lands in the chimney.** The big fish lets go by moving right, and
   A and B fall to (16,12) and (14,14). The clean-up is proved optimal from there (table
   above).

## Rules learned the hard way

Each of these cost one hypothesis and took one replay to settle.

- **Lowering a held stack kills the lifter.** The test was the big fish moving down to drop
  C onto E. A and B fall one cell onto it, and a falling item kills a fish unless its support
  chain reaches a wall. So a held stack can't be lowered, and neither fish can carry a load
  downwards.
- **Moving a held stack sideways usually kills the lifter.** `CheckDeadMove` kills a fish
  when an item just pushed sideways ends up directly on it and every support path of that
  item ends at a fish standing directly under it (`IsOnHolderBacks`). A wall in a path saves
  the fish, and so does a second fish reached through another item. Checked by sending `L`
  after move 127: the big fish pushes A, B and C left, C lands on the floor at x=12 (no E
  prop needed), and the big fish dies because A rests on it alone.
- **A small fish may hold a heavy item only if that item is also on a strong pad** (a wall,
  or the big fish, through another path). `IsOnStrongPad` walks every support path.
- **A heavy plug can be pushed sideways while a jack holds it,** as long as the jack piece
  stays out of the plug's new column. That works leftwards here (yc ≤ 11) but never
  rightwards.

## Dead ends (each checked by replay or tail search)

- **The small fish holds the debris while the big fish goes down.** Needs C on E first,
  which means lowering the stack (fatal, see above). The tail proof from 129 covers it too.
- **Six lifts, with E pushed in along row 17.** Covered by the proof from 128.
- **B first, then A.** A lands on B; then pushing B over the hole drops it into the hole,
  blocking the corridor.
- **The small fish pushes A all four times.** That saves the big fish 20 moves, but the small
  fish is then locked out of the pocket. Two small-fish pushes plus B stopped at x=12 comes
  out even.
- **E first, then A, on the small fish's route.** Also 74 moves, and the big fish's parking
  conflicts.
- **D as riser, prop or lever; A on the ledge as the lift handle; three-item jacks.**
  Geometrically impossible at yc=16.

## Lessons for other levels

1. **Tail-search a known solution backwards.** From late states the optimal rest is cheap to
   prove. Step the start back until a search no longer finishes: here 155 took 0.4M
   expansions and 108 took 49M. Any improvement must change the state before the last
   start that finished. That narrows a 252-move problem to its first 100 moves.
2. **Search to milestones, not to `solved`.** A goal predicate such as `C.y<=9` or
   `B@15,13 s@19,17` turns one infeasible search into several small ones. Each is a proof
   about one phase.
3. **Decompose by fish.** Park one fish out of the way and solve the other's route to the
   reference's targets. If that equals the reference's count, that fish is optimal for
   those targets.
4. **Enumerate mechanisms geometrically before planning.** The jack enumeration took
   seconds in Python. It answered "which lift positions exist at all", and its surprises
   (the D variants) were quick to rule out.
5. **Test each hypothesis by replay at once.** The fall rule above was a 20-second check. It
   would have cost hours of planning on paper.
6. **Holding and letting go are the expensive part of lifting levels.** Before planning, list
   who can hold what (stress rule), what a release drops and where it lands, and what a
   held stack can still do (nothing sideways, nothing down).

## Open

- **The opening (moves 0–94) has not been searched exhaustively.** From 94 the search ran
  out at bound 217. Every alternative I could construct by hand is impossible or no shorter,
  and the window optimiser's windows up to 148 found nothing.
- **The left push of the held stack is the one idea not fully closed.** At yc ≤ 11 it
  drops C onto the floor at x=12 and frees column 13 without E. The big fish would survive if
  A also rested on something that leads to a wall or to the small fish through another item,
  for example E carried by the small fish under A's foot at (16–17,12).
  - I found no way to get E there. It can't fall onto a fish or be pushed onto one, and the
    one spot where the small fish can lift it (E on the ledge at (18–19,13)) puts it under
    A's lower hook only at yc=13.
  - Even with the push, A and B would still fall into the chimney. A would land at (15,12)
    and B at (13,14), with B's foot in the hole, so the big fish would still need a clean-up.
- **The 242 may come from an older version of the game with different rules.** It can't be
  checked without the solution file.
- **A prefix-and-goal search in `ffsolve` would be worth adding.** Something like
  `solve --prefix FILE --goal "<predicate>"` would make backwards tail searches and
  milestone searches a standard step for every level. `fftrace` (session scratch) is a
  working prototype of both, including the compact state table.
