# transformer/ — Fish Fillets as weight-space programming

LoopedWSP (mbzuai-oryx.github.io/LoopedWSP) writes every weight of a small looped
transformer by hand. The model has one token per maze cell and 4 attention heads, each
reading one neighbour, and runs one block 2n times. It then executes a BFS wave exactly, on
mazes of any size, with no training.

This tree asks how far the same idea goes for Fish Fillets:

- multi-cell rigid bodies, push chains and weights;
- gravity in rounds, three death rules, automatic exits;
- a state space that is the product of every item's position.

The answer, in short:

- **The rules fit.** One block with 5,545 nonzero weights runs `Room.ApplyMove` for every
  level of the game. It is checked move by move against the C# engine.
- **The heuristic fits.** The fish's walls-only exit distance is the maze wave itself.
- **Solving fits only where the whole state graph fits in the token set**, i.e. the
  solver's micro levels. Real levels need a search over far more states than any token set
  holds. The transformer can then be that search's world model, at about 10^4–10^5 times
  the cost of the C# engine.

Details, numbers and what it means: `solver/docs/037-2026-12-07-looped-transformer.md`.

## How the weights are made

Writing ~1,000 neurons and ~40 attention heads by hand cannot be reviewed, so
`fft/wsp.py` is a small rule compiler in the style of Tracr/RASP. A program declares:

- **fields**: named integer slots in the residual stream;
- **heads** of fixed kinds:
  - *neighbour read* (the article's `-λ·|q−k|²` score);
  - *cell → its model*;
  - *model → any of its cells*;
  - *broadcast from the control token*;
  - *control → any model*;
  - *code match*;
- **rules**: `target ← value when literal ∧ literal ∧ …`.

`Prog.compile()` turns that into the exact matrices of one block, `x += attn(x)` then
`x += relu(x·W1)·W2`, with no normalisation. A rule becomes the neurons
`relu(term − K·g)`, where `g` counts its false literals, plus one `−relu(target − K·g)`
neuron that removes the old value.

There are two executors. `step_dense` multiplies the real matrices with a real softmax.
`step_fast` computes the same function with gathers, skipping neurons whose gate is provably
closed. Tests check they agree bit for bit.

## The three programs

| program | tokens | what one loop does | checked against |
|---|---|---|---|
| `distance.py` | one per room cell (the fish's anchor), two facings each | one BFS layer; shape-offset heads compute "fits" and "can leave" first | `RelaxedDistance.ToExit`, every level, both fish |
| `physics.py` | room cells + 1-cell border margin, one per model, a control token | one step of a phase machine: push closure, veto, commit, settle rounds (shift, death closures, ChangeState, fallout, landslip) | `ffsolve trace`: every reference solution, random walks |
| `solve_wave.py` | one per candidate state (every placement of every movable model) | one BFS layer over the state graph; edges by a code-match head | the micro levels' `# expect` |

`astar.py` runs a plain A* that calls the physics transformer for successors and the
distance transformer for the estimate.

## Running

```
python -m unittest discover tests
python -m fft weights
python -m fft distance --all
python -m fft verify --all [--walks 4 --length 300]
python -c "from fft import solve_wave as S; S.solve('push-chain')"
python -c "from fft import astar as A; A.astar('swim-turn')"
```

Python 3.15 and NumPy only (3.13 works too). The C# comparisons need the solver's Release build
(`scripts\build-solver.ps1`).
