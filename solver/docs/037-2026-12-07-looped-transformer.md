# 037 — Fish Fillets as weight-space programming: looped transformers with written weights (2026-12-07)

The question came from the LoopedWSP article (mbzuai-oryx.github.io/LoopedWSP). Can a
transformer whose weights are *written*, not trained, solve Fish Fillets levels, as the
article's transformer solves mazes?

The article's maze model:

- one token per cell, a 35-number state;
- 4 attention heads, each reading one neighbour through the sharp score
  `−100·|Δpos − offset|²`;
- a ReLU MLP made of threshold gadgets;
- one shared block, run 2n times.

It runs a BFS wave from the goal and grows the path back. It scores 100% on 30×30
Maze-Hard and keeps working at 100,000×100,000, while trained looped models score 0%.

New tree `transformer/` (Python 3.13 + NumPy). All weights are written (generated from
rule programs, never trained), and the C# engine is the ground truth everywhere, via the new
`ffsolve trace` command.

## Results

| piece | what it is | checked against | result |
|---|---|---|---|
| distance | the fish's walls-only exit distance: the maze wave | `RelaxedDistance.ToExit` | **164/164** fields (82 levels × 2 fish) identical |
| physics | one `Room.ApplyMove` (push, fall, 3 death rules, corpses, exits) | `ffsolve trace` | **80/80** reference solutions, **31,549** moves, 0 mismatches; **25,500** random-walk moves on 24 levels, 0 mismatches |
| in-network solver | one token per candidate state, BFS wave over the state graph | micro levels' `# expect` | **10 micro levels** (2,088–10,662 state tokens): 8 optimal solutions, 2 correctly unsolvable |
| A* + transformers | physics and estimate by the transformers, search outside | `# expect` | **16/16** solvable micro levels solved optimally (up to 612 expansions) |
| real levels | the same A* on noground | C# A*: 94k expansions, 4.5 s | no solution in 25 min (14k expansions, bound 27 of 44) |

The rules and the estimate fit into written weights, exactly, for every level of the game.
*Solving* fits only where the state graph fits.

- **Inside the network**: one token per state. The micro levels (≤ 10⁴ states) work. A
  real level has 10¹⁶–10¹⁷ candidate placements.
- **With the network as the engine of an outside search**: it works, at roughly 10⁴ times
  the cost of the C# engine. That is fine for micro levels and out of reach for the levels
  the C# search itself cannot finish (corals: >250M states, solver/docs/036).

## How the weights are written: a rule compiler

The physics block has 954 neurons and 38 heads, which nobody can review as matrices. So
`fft/wsp.py` is a small compiler in the style of Tracr/RASP. A program declares three
things.

**Fields**: named non-negative integer slots in the residual stream. Every token also
carries `one` (the bias) and a type flag: sink, control, model or cell.

**Heads** of a few fixed kinds, each an exact quadratic score:

- *neighbour read*: the article's `−λ|q−k|²`, with `x²+y²` as a key feature;
- *cell → its model*: match `occ` against the model id;
- *model → any of its cells*: score `−2λ(id−occ)² + λ·flag`, so the softmax concentrates on
  flagged cells if there are any;
- *broadcast from the control token*;
- *control → any or min over models*;
- *code match* between two vectors.

λ = 1000, so in float64 every softmax is exactly one-hot or an exact average over tied
keys. A sink token (score −λ/2) answers when nothing matches.

**Rules**: `target ← value when l1 ∧ l2 …`. The value is a sum of `c·relu(affine)` terms;
the gadgets are equality as a 3-ReLU bump, `≥1`, `min(1,·)`, copy and increment. A rule
compiles to `relu(term − K·g)` neurons plus `−relu(target − K·g)`, where `g` is the number
of false literals. With g = 0 the target is replaced; with g ≥ 1 every neuron is 0.

The result is one block, `x += Σ_h softmax(xWq·(xWk)ᵀ)·xWvo` then `x += relu(xW1)·W2`,
with no normalisation, run in a loop.

Two executors run it. `step_dense` multiplies the real matrices. `step_fast` computes the
same function with gathers and skips neurons whose gate is provably closed (other phase,
other token type), in the manner of a mixture of experts. A test checks they are bitwise
equal.

| block | fields D | heads | neurons | matrix entries | nonzero |
|---|---|---|---|---|---|
| physics | 373 | 38 | 954 | 6.10M | **5,545** |
| distance, big fish | 169 | 26 | 200 | 0.86M | 1,359 |
| distance, small fish | 115 | 17 | 146 | 0.28M | 939 |
| wave solver (2 movable models) | 134 | 13 | 229 | 0.33M | 1,784 |

For comparison, the article's maze transformer has 19,936 weights. **The same physics
weights run every level** (rooms up to 53×39, up to 112 models), as the article's maze
weights run every maze size.

## Stage 2: the distance field is the maze

`fft/distance.py` is the article's wave, ported:

- one token per room cell, read as the fish's anchor, with two facings;
- shape-offset heads compute "the fish fits here" and "it can leave from here";
- then one BFS layer per loop, where an anchor counts the loops it waited.

It is identical to `RelaxedDistance.ToExit` on the walls-only grid, on every level, for
both fish, in 13–75 loops. It was right the first time it ran.

## Stage 1: the physics, `Room.ApplyMove`, in one block

`fft/physics.py` has these tokens:

- room cells plus a one-cell margin that always holds the border, as the C# field reads
  "border" everywhere out of bounds;
- one token per model (id 0 = empty, M+1 = the border);
- a control token that carries a phase machine.

Phases follow the C# rule by rule:

- **DEC**: which unit, turn or push.
- **Fast lane**: `TryFastMove`. A turn with no pending corpse just flips (5 loops). An inert
  step (open water ahead, nothing but wall resting on the fish, no goal model at the edge)
  is a bare shift (~10 loops).
- **RES/BLK**: the push closure and its veto (`CanMoveOthers`/`CanDir`). Masking along
  the C# recursion reduces to plain reachability with the pusher invisible.
- **COMMIT**: `MoveDirBrute`.
- **The settle round, until fresh**:
  - shift every moving model (`OccupyNewPos`, 4 neighbour heads);
  - death closures (`CheckDeadFall`, `CheckDeadStress`, and `IsOnHolderBacks` once per
    candidate item, pads as a set as `ModelCollector` deduplicates);
  - `ChangeState` (turns, deaths, the 14-round corpse countdown and removal);
  - `Fallout`: fully-out models leave; `GetBorderDir` is the same push closure with power
    FIXED, probed L, R, U, D;
  - `Landslip`: the stoned closure, and whatever is not stoned falls.

Every closure is a **pipelined fixpoint**, three loops per hop:

1. a model's lane flag is copied into its cells (occupant head);
2. a cell sees the flag in its neighbour (neighbour head);
3. the model collects it from all its cells (model-any head).

The control token ends a closure after 4 loops without a join.

**Verification** (`python -m fft verify`) compares `x, y, facing, alive, out, lost,
deathRounds` and the accept flag, move by move.

- **All reference solutions** except windoze (extra fish, output plug, scripted turns): 80/80
  levels, 31,549 moves, 0 mismatches. That covers pushes, chains, heavy items, falls,
  goal-out items leaving, and every fish exit.
  - Loops per move: 40.8 on average, from 21 (briefcase) to 189 (gems, 112 models, long
    closures).
  - The full run took ~6 h on 11 processes.
- **Random walks** (`--walks`, every symbol at random, blocked moves included): 13 small
  levels × 4 walks and 11 medium levels × 3 walks, 300 moves each.
  - 25,500 moves, 0 mismatches.
  - The walks contained 47 deaths, 12 corpse removals, 6 exits and 248 moves where items
    moved.
- **Re-check after the fix below**: 14 of the solutions again (1,656 moves), and the walks,
  all with the final code.

**The one real bug the walks found.** In the first walk run, `CheckDeadMove` never killed:
duckie, gems and snowman differed at the first fish crushed by an item pushed onto its back.
`IsOnHolderBacks` was computed correctly. But the decision loop read the "directly under the
candidate" flag two loops after it was produced, when it had already been cleared. Solutions
never contain a death, so 31,549 solution moves could not catch it. The fix stores the flag
in a field, and `test_against_ffsolve_crushed_by_a_push` pins it.

## Stage 3a: solving inside the network

`fft/solve_wave.py` runs the article's algorithm on the whole state graph:

1. **Tokens**: one per *candidate state*, i.e. every placement of every movable model
   (anchors that fit between the walls, plus "out" for goal models), times the fishes'
   facing, without overlaps.
2. **Transitions**: every (state, move) is played by the physics block.
3. **Edges**: eight code-match heads, one per move symbol, find the successor's token. The
   sink answers when a move kills a fish.
4. **Search**: a backward BFS wave from the solved states, each newly reached state pointing
   to its first reached successor. Then a forward path wave from the start numbers the moves.
   The read-out is the move string.

| micro level | state tokens | physics runs | wave loops | result | `# expect` |
|---|---|---|---|---|---|
| sealed | 14 | 112 | 3 | unsolvable | none |
| exit-detour | 22 | 176 | 18 | `llll` | 4 |
| swim-turn | 48 | 384 | 48 | 14 moves | 14 |
| blocked-exit | 76 | 608 | 8 | unsolvable | none |
| goal-out-push-right | 390 | 3,120 | 27 | `drrrrrr` | 7 |
| goal-out-drop-hole | 608 | 4,864 | 24 | `llllll` | 6 |
| goal-out-wedge | 2,088 | 16,704 | 108 | 34 moves | 34 |
| drop-trap-well | 4,362 | 34,896 | 81 | 25 moves | 25 |
| push-chain | 5,652 | 45,216 | 33 | `rrrrrrrrr` | 9 |
| detour-wedge | 10,662 | 85,296 | 81 | 25 moves | 25 |

The wave itself costs one loop per move of the optimum. The cost is in the tokens: every
token needs 8 physics runs (detour-wedge: 13 min on 3 processes). The other micro levels
have 5·10⁴ (pairwise-unsound) up to 1.6·10⁹ (identical-blocks) candidate states, and real
levels far more:

| level | product of placements of the movable models |
|---|---|
| noground | 2.1·10¹⁶ |
| start | 1.5·10¹⁷ |
| corals | 3.0·10¹⁷ |

This is the core difference from the maze. A maze's state space *is* its grid, so a token
per cell is a token per state. In Fish Fillets the state space is the product over the
items, and no weight trick shrinks it.

## Stage 3b: A* outside, transformers inside

`fft/astar.py` is a plain A* with batch expansion over a process pool. Successors come from
the physics transformer. The estimate is the sum of the exit distances (distance
transformer) of the fish that must leave; a `goal_alive` fish adds nothing.

On all 16 solvable micro levels it finds the optimum:

| level | moves | expansions |
|---|---|---|
| exit-detour | 4 | 4 |
| goal-out-drop-hole | 6 | 21 |
| goal-out-push-right | 7 | 13 |
| push-chain | 9 | 9 |
| fall-kill-trap | 11 | 33 |
| identical-blocks | 12 | 78 |
| swim-turn | 14 | 20 |
| heavy-shared | 15 | 104 |
| support-bound | 16 | 60 |
| heavy-gate | 24 | 612 |
| drop-trap-well | 25 | 67 |
| detour-wedge | 25 | 67 |
| perf-crossing | 27 | 479 |
| two-fish-wedge | 33 | 520 |
| pairwise-unsound | 33 | 456 |
| goal-out-wedge | 34 | 115 |

identical-blocks shows the contrast: 1.6·10⁹ tokens for the wave, 78 expansions for A*.

**The first real level, noground** (C# A*: 94k expansions, 4.5 s):

- The transformer A* got **no solution in its 25-minute budget** on 9 processes.
- In that time it made 14,107 expansions: ~113k physics runs, 2.95M block applications.
- Its bound reached f = 27 of the optimum's 44.
- It lacks the C# search's pruning (stuck items, reversal skip, merged items), so it needs
  at least the C# search's 94k expansions. That is several hours for the smallest solved
  real level.

**Throughput.**

- **C# engine**: 0.16M moves/s on noground (`ffsolve bench`), measured on the machine while
  it was loaded.
- **Physics transformer**: ~2.3 ms per loop and ~41 loops per move there, so about 0.1 s per
  move, on an idle core. That is roughly 1.6·10⁴× slower.

Part of the gap is this machine (Python is x64 under emulation on a Snapdragon, single-
threaded NumPy). Most of it is the method: 20–190 sequential block applications per move,
each touching every token.

corals' C# A* stopped at 250M stored states with no solution (solver/docs/036). At this
throughput even its *failed* search would take years. The transformer cannot shorten corals;
it can only reproduce what the C# engine computes, slower.

## What this shows

1. **The rules of a real physics puzzle fit in written weights, exactly.** About 5.5k
   nonzero weights, one block, every level. The pieces that make it work are the article's
   sharp-quadratic attention, plus two head kinds for rigid multi-cell bodies (cell ↔ its
   model) and a control token running a phase machine with data-dependent transitions.
2. **The heuristic is the maze.** The walls-only distance needed nothing beyond the
   article's construction.
3. **Planning is where the analogy breaks.** The article's planner is "one token per
   state". That is exactly right for a maze and hopeless for Fish Fillets. The only scalable
   use found here is the transformer as the world model of an outside search. That works, it
   is exact, and it is far slower than the engine it reproduces.
4. **Training was not tried.** The user chose written weights, and this machine has no GPU
   or PyTorch. The article's evidence is that gradient descent does not find such weights.

## Lessons for writing weights

- **A compiler beats writing matrices.** Every bug was a rule-level bug; none was a matrix
  bug. The rule program reads like the C# it mirrors.
- **Decide phases must not read pulses.** Pulses (fields cleared every block) survive one
  loop. The CheckDeadMove bug was a decision two loops after its pulse.
- **Positive literals only on 0/1 fields.** `chg` counted joins per model (2 when two
  lanes joined at once). Used as a literal, it made a gate negative and the quiet counter
  jumped to −8192.
- **Exclusive rules.** Two rules writing one field in one loop add their holds:
  `x ← 0` with `x ← 1` gave `1 − 2x`.
- **Pipelines need priming.** A closure needs a reset loop and a copy-refresh loop before
  it starts, or stale copies join models. The quiet threshold has to cover the 3-loop hop.
- **Leftover control state leaks.** The player's push direction stayed set while the exit
  probe set another, so two directions were live and the duplicated pulse cancelled a
  `!inR` literal. COMMIT now clears it.
- **Name collisions are silent.** The wave's code component `c2` was also the code's
  squared norm.
- **Solutions alone are not a test.** They never die, never leave corpses and never get
  blocked. Random walks found the one bug that 31k solution moves did not.
- **Environment.** Python on this machine is x64 under emulation, and OpenBLAS starts
  threads in every pool worker. Use `OPENBLAS_NUM_THREADS=1`. Multiprocessing needs worker
  functions in an importable module (`fft/jobs.py`), never in `__main__` or stdin.

## Open

- **Random walks on the big levels** (above 1,000 cells) were not run; their solutions all
  match.
- **Speed.** The phase machine could skip whole death closures when nothing can die. A
  batched executor (many boards per NumPy call) would also help, as would a native port.
  None of this changes the conclusion, only the constant.
- **windoze** (extra fish, output plugs, scripted turns) is out of scope.
- **A trained baseline** (as the article's comparison) was not attempted.
