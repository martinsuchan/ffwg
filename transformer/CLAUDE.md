# transformer/CLAUDE.md: looped transformers with hand-written weights

Loaded on demand when Claude touches files under `transformer/`. Background and results:
`transformer/README.md` and `solver/docs/037`.

## What it is

Fish Fillets as weight-space programming, in the spirit of LoopedWSP
(mbzuai-oryx.github.io/LoopedWSP). Looped transformer blocks whose every weight is
generated from a readable rule program. Nothing is trained, and NumPy is the only
dependency. Three programs:

```
fft/wsp.py          the rule compiler (fields, gadgets, head kinds) + dense and fast executors
fft/distance.py     walls-only exit distance of one fish: the maze wave (RelaxedDistance.ToExit)
fft/physics.py      one Room.ApplyMove: push closure, settle rounds, deaths, exits
fft/solve_wave.py   a micro level solved in-network: one token per candidate state, BFS wave
fft/astar.py        A* outside, physics + distance transformers inside
fft/verify.py       move-by-move comparison with `ffsolve trace` (the C# engine)
fft/level.py        solver/levels/*.json and the solver's micro *.lvl levels
```

## Commands (from transformer/)

```
python -m unittest discover tests          # fast suite (C# checks skip without the solver build)
python -m fft distance --all               # distance transformer vs C#, every level, both fish
python -m fft verify --all [--walks K]     # physics transformer vs C#, every solution / random walks
python -m fft weights                      # weight counts
```
`scripts\test-transformer.ps1` runs the suite from the repo root. Set
`OPENBLAS_NUM_THREADS=1` for parallel runs (the process pool already uses one process per core).

## Invariants

- **The weights are generated, never edited.** Change the rule program in `fft/*.py`. The
  compiler (`Prog.compile`) is the only thing that writes matrices.
- **Dense and fast executors must agree.** The fast executor may only skip work that is
  provably zero: neurons of another phase or token type, and attention computed as a gather.
  `tests/test_fft.py` checks the two are bitwise equal.
- **Ground truth is the C# engine** (`ffsolve trace`), never this tree. After any change to
  `fft/physics.py`, rerun `python -m fft verify --all`.
- **Gadget rules hold only for in-range values:**
  - every field is a non-negative integer;
  - a rule's values stay within its K;
  - positive literals only on 0/1 fields (a counter may only appear negated or inside a value);
  - two rules writing one field in one phase need exclusive literals.

  Breaking one of these silently corrupts the residual stream.
- windoze and windoze-bonus (extra fish, output plugs, scripted turns) are out of scope.
