"""Stage 3a: a level solved inside the network - the LoopedWSP maze algorithm
run on the level's whole state graph.

In the maze, a token is a cell and the wave runs over the grid. Here a token is
a *candidate state*: one placement of every movable model (anchors where its
shape fits between the walls, or "out" for a model that may leave), with the
fishes' facing. There is one token for every combination, valid or not, as the
maze has a token for every cell, wall or not.

1. Transitions: every (state, move) is played by the physics transformer
   (Stage 1). Its read-out is the successor's code.
2. Edges: 8 attention heads, one per move symbol, match the successor's code
   against every state's code (score -lam*|q-k|^2; the sink if no state matches,
   e.g. when the move kills a fish).
3. The wave: solved states start reached; one BFS layer per loop, and each newly
   reached state points to its first already-reached successor.
4. The path: a second wave from the start along the pointers numbers the moves.
   The read-out is the move string.

The number of tokens is the product of the models' placements, which is what
limits this to the micro levels.
"""

from __future__ import annotations

import itertools
import os
from concurrent.futures import ProcessPoolExecutor

import numpy as np

from . import distance as D
from . import level as L
from .wsp import Geometry, Prog, aff, v_aff, v_const, v_copy, v_min1

MOVES = "udlrUDLR"
OFF = 1024
SENT = 3000          # a code component no state has: "no successor"


def movable(level: L.Level):
    out = []
    for i, m in enumerate(level.models):
        w, _, alive = m.params
        if alive or w < L.FIXED or m.goal_out:
            out.append(i)
    return out


def candidate_states(level: L.Level, limit: int = 2_000_000):
    """Every placement of the movable models (no overlaps), fish facing both ways."""
    walls = D.wall_grid(level)
    W, H = level.width, level.height
    mov = movable(level)
    options = []
    for i in mov:
        m = level.models[i]
        alive = m.params[2]
        opts = []
        for y in range(H):
            for x in range(W):
                if all(0 <= x + dx < W and 0 <= y + dy < H and not walls[y + dy, x + dx] for dx, dy in m.cells):
                    cells = frozenset((x + dx, y + dy) for dx, dy in m.cells)
                    for left in ((1, 0) if alive else (int(m.is_left),)):
                        opts.append((x, y, left, 0, cells))
        if m.goal_out:
            for left in ((1, 0) if alive else (int(m.is_left),)):
                opts.append((-1000, -1000, left, 1, frozenset()))
        options.append(opts)
    total = 1
    for o in options:
        total *= len(o)
    if total > limit:
        raise ValueError(f"{level.name}: {total:,} candidate placements - too many tokens")
    states = []
    for combo in itertools.product(*options):
        seen = set()
        ok = True
        for c in combo:
            if seen & c[4]:
                ok = False
                break
            seen |= c[4]
        if ok:
            states.append(combo)
    return mov, states


def full_state(level, mov, combo):
    """Per-model [x, y, left, alive, out, lost, death] as the physics transformer takes it."""
    st = [[m.x, m.y, int(m.is_left), int(m.params[2]), 0, 0, 0] for m in level.models]
    for i, c in zip(mov, combo):
        x, y, left, out, _ = c
        st[i] = [x, y, left, int(level.models[i].params[2]), out, out, 0]
    return st


def code_of(level, mov, st):
    """The matching code of a full state: (x, y, left, out) of every movable model,
    or None when a fish is dead (such states are not tokens)."""
    c = []
    for i in mov:
        x, y, left, alive, out, lost, death = st[i]
        if level.models[i].params[2] and not alive:
            return None
        c += [x + OFF, y + OFF, left, out]
    return c


# ---------------------------------------------------------- transitions --
_W = {}


def _worker_init(name):
    from . import physics as P
    lvl = L.load(name)
    prog = P.build()
    _W["P"], _W["lvl"], _W["blk"] = P, lvl, prog.compile()
    _W["board"] = P.Board(prog, lvl)


def _transitions(args):
    lo, hi = args
    P, lvl, blk, board = _W["P"], _W["lvl"], _W["blk"], _W["board"]
    mov, states = _W["mov_states"]
    res, loops = [], 0
    for s in range(lo, hi):
        st = full_state(lvl, mov, states[s])
        row = []
        for mv in MOVES:
            ok, nxt, n, _ = P.run_move(blk, board, st, mv)
            loops += n
            row.append(code_of(lvl, mov, nxt))
        res.append(row)
    return lo, res, loops


def _worker_init_states(name):
    _worker_init(name)
    lvl = _W["lvl"]
    _W["mov_states"] = candidate_states(lvl)


def transitions(name, jobs=None):
    level = L.load(name)
    mov, states = candidate_states(level)
    n = len(states)
    jobs = jobs or max(1, (os.cpu_count() or 2) - 1)
    chunk = max(1, n // (jobs * 8) + 1)
    succ = [None] * n
    loops = 0
    with ProcessPoolExecutor(max_workers=jobs, initializer=_worker_init_states, initargs=(name,)) as ex:
        for lo, res, nl in ex.map(_transitions, [(i, min(n, i + chunk)) for i in range(0, n, chunk)]):
            succ[lo:lo + len(res)] = res
            loops += nl
    return level, mov, states, succ, loops


# ------------------------------------------------------------- the wave --
def build_wave(ncode: int) -> Prog:
    p = Prog("wave", K=1.0e9)        # codes and their squares are large integers
    code = [f"c{k}" for k in range(ncode)]
    for m in range(len(MOVES)):
        p.head_match([f"s{m}_{k}" for k in range(ncode)], f"s{m}_n", code, "cn", {"reached": f"r{m}"})
    p.head_match(code, "cn", [f"pc{k}" for k in range(ncode)], "pcn", {"onpath": "po", "step": "ps"})
    p.head_bcast({f"P_{ph}": f"ph_{ph}" for ph in ("SRC", "WAVE", "PATH")})
    p.s("nr")
    for f in ("sr", "gp"):
        p.f(f)
    p.head_ctrl_any("nr", "any_nr", over="t_cell")
    p.head_ctrl_any("sr", "any_sr", over="t_cell")
    p.head_ctrl_any("gp", "any_gp", over="t_cell")
    rs = [f"r{m}" for m in range(len(MOVES))]
    with p.when("t_cell"):
        with p.phase("SRC"):
            p.rule("reached", v_copy("goal"))
        with p.phase("WAVE"):
            with p.when("!reached"):
                p.rule("reached", v_min1(aff(*[(r, 1) for r in rs])))
                p.rule("d", v_copy("d", 1))
                p.add("nr", v_min1(aff(*[(r, 1) for r in rs])))
                for m in range(len(MOVES)):
                    p.rule(f"ptr{m}", v_const(1), rs[m], *[f"!{r}" for r in rs[:m]])
        p.rule("sr", v_aff(aff(start=1, reached=1, one=-1)))
        p.rule("gp", v_aff(aff(goal=1, onpath=1, one=-1)))
        with p.phase("PATH"):
            p.rule("onpath", v_copy("start"), "!started")
            p.rule("started", v_const(1))
            p.rule("onpath", v_const(1), "started", "!onpath", "po")
            p.rule("step", v_copy("ps", 1), "started", "!onpath", "po")
            # the pointer successor's code, for on-path tokens only (others never match)
            for k in range(ncode + 1):
                tgt = f"pc{k}" if k < ncode else "pcn"
                for m in range(len(MOVES)):
                    src = f"s{m}_{k}" if k < ncode else f"s{m}_n"
                    p.rule(tgt, v_copy(src), "onpath", f"ptr{m}")
                p.rule(tgt, v_const(SENT if k < ncode else SENT * SENT * ncode), "!onpath")
    with p.when("t_ctrl"):
        with p.phase("SRC"):
            p.rule("P_SRC", [])
            p.rule("P_WAVE", v_const(1))
        with p.phase("WAVE"):
            p.rule("waited", v_const(1))
            p.rule("P_WAVE", [], "any_sr")
            p.rule("P_PATH", v_const(1), "any_sr")
            p.rule("P_WAVE", [], "!any_sr", "waited", "!any_nr")
            p.rule("done", v_const(1), "!any_sr", "waited", "!any_nr")     # unsolvable
        with p.phase("PATH"):
            p.rule("done", v_const(1), "any_gp")
    return p


def run_wave(level, mov, states, succ, start_code, dense=False, cap=100000, debug=None):
    ncode = 4 * len(mov)
    prog = build_wave(ncode)
    blk = prog.compile()
    F = prog.fields
    n = 2 + len(states)
    x = np.zeros((n, len(F)))
    x[:, F["one"]] = 1
    x[0, F["t_sink"]] = 1
    x[1, F["t_ctrl"]] = 1
    x[1, F["P_SRC"]] = 1
    toks = np.arange(2, n)
    x[toks, F["t_cell"]] = 1
    codes = []
    for s, combo in enumerate(states):
        c = code_of(level, mov, full_state(level, mov, combo))
        codes.append(c)
        t = 2 + s
        for k, v in enumerate(c):
            x[t, F[f"c{k}"]] = v
        x[t, F["cn"]] = sum(v * v for v in c)
        for m in range(len(MOVES)):
            sc = succ[s][m] or [SENT] * ncode
            for k, v in enumerate(sc):
                x[t, F[f"s{m}_{k}"]] = v
            x[t, F[f"s{m}_n"]] = sum(v * v for v in sc)
        st = full_state(level, mov, combo)
        solved = all((not md.goal_out) or (st[i][4] and (md.goal != "goal_escape" or st[i][3]))
                     for i, md in enumerate(level.models))
        x[t, F["goal"]] = solved
        x[t, F["start"]] = c == start_code
    geo = Geometry(n=n, ctrl=1, sink=0, cells=toks, model_tok=np.zeros(1, dtype=np.int64), neighbor={},
                   by_type={"t_cell": toks, "t_model": np.zeros(0, dtype=np.int64), "t_ctrl": np.array([1]),
                            "t_sink": np.array([0])})
    loops = 0
    phases = ("SRC", "WAVE", "PATH")
    while x[1, F["done"]] < 0.5 and loops < cap:
        ph = max(phases, key=lambda q: x[1, F[f"P_{q}"]])
        x = blk.step_dense(x) if dense else blk.step_fast(x, geo, ph)
        loops += 1
        if debug:
            debug(loops, ph, x, F)
    on = [s for s in range(len(states)) if x[2 + s, F["onpath"]] > 0.5]
    if not on:
        return None, loops, blk
    on.sort(key=lambda s: x[2 + s, F["step"]])
    moves = ""
    for s in on:
        ptr = [m for m in range(len(MOVES)) if x[2 + s, F[f"ptr{m}"]] > 0.5]
        if x[2 + s, F["goal"]] > 0.5:
            break
        moves += MOVES[ptr[0]]
    return moves, loops, blk


def solve(name, jobs=None, log=print):
    import time
    t = time.time()
    level, mov, states, succ, phys_loops = transitions(name, jobs)
    t1 = time.time()
    # the start: the level as loaded, settled by the physics (a turn there and back is not
    # needed: the start of every micro level is already settled)
    st0 = [[m.x, m.y, int(m.is_left), int(m.params[2]), 0, 0, 0] for m in level.models]
    moves, loops, blk = run_wave(level, mov, states, succ, code_of(level, mov, st0))
    t2 = time.time()
    if log:
        log(f"{name}: {len(states):,} state tokens, {len(states) * len(MOVES):,} physics runs "
            f"({phys_loops:,} loops, {t1 - t:.1f}s), wave {loops} loops ({t2 - t1:.1f}s): "
            f"{'unsolvable' if moves is None else f'{len(moves)} moves {moves}'}")
    return dict(level=name, states=len(states), physics_loops=phys_loops, wave_loops=loops,
                moves=moves, expect=level.expect, seconds=t2 - t, wave_weights=blk.weight_counts())
