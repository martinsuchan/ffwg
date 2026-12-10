"""Stage 2: the walls-only exit-distance field of one fish, as a looped
transformer (the LoopedWSP maze wave, ported to Fish Fillets).

One token per room cell, read as the fish's *anchor* there. Each cell carries
two (reached, distance) pairs, one per facing. The program:

  FIT    shape-offset heads read the wall/in-room/edge flags under every cell the
         fish would cover, and next to it: does the fish fit here, and could it
         leave the room by itself from here (RelaxedDistance.Fits / CanLeave)?
  LEAVE  per direction: touches that edge and nothing solid beyond it.
  SRC    leaving anchors start the wave at distance 0, both facings.
  WAVE   one BFS step per loop: an unreached anchor becomes reached when the
         anchor one move away is (up, down, the way it faces, or the turn),
         and counts the loops it waited - that count is its distance.

Ground truth: `ffsolve trace <level> --distances` (RelaxedDistance.ToExit with
the walls-only grid). The fish's shape is an input to the builder - the two
fish of the game give two programs, as the article builds one per task.
"""

from __future__ import annotations

import numpy as np

from .level import FIXED, Level
from .wsp import Geometry, Prog, aff, v_aff, v_copy, v_const, v_min1, v_pos

DIRS = {"L": (-1, 0), "R": (1, 0), "U": (0, -1), "D": (0, 1)}
PHASES = ("FIT", "LEAVE", "SRC", "WAVE")


def _name(o):
    return f"{o[0]}_{o[1]}".replace("-", "m")


def build(shape: list) -> Prog:
    p = Prog("distance")
    S = list(shape)
    N = {e: [(cx + dx, cy + dy) for cx, cy in S] for e, (dx, dy) in DIRS.items()}
    offsets = sorted(set(S) | {o for e in N for o in N[e]})
    for f in ("wall", "inroom", "eL", "eR", "eU", "eD"):
        p.f(f)
    for o in offsets:
        p.head_neighbor(o[0], o[1], {f: f"{f}@{_name(o)}" for f in ("wall", "inroom", "eL", "eR", "eU", "eD")})
    # wave neighbours (own facing layers)
    p.head_neighbor(0, -1, {"rL": "up_rL", "rR": "up_rR"})
    p.head_neighbor(0, 1, {"rL": "dn_rL", "rR": "dn_rR"})
    p.head_neighbor(-1, 0, {"rL": "lf_rL"})
    p.head_neighbor(1, 0, {"rR": "rt_rR"})
    # phases live in the control token; every token reads them
    p.head_bcast({f"P_{ph}": f"ph_{ph}" for ph in PHASES})
    p.s("nr")                       # anchors newly reached this loop (cleared every block)
    p.head_ctrl_any("nr", "nr_any", over="t_cell")

    n = len(S)
    with p.when("t_cell"):
        with p.phase("FIT"):
            p.rule("fits", v_pos(aff(*[(f"inroom@{_name(o)}", 1) for o in S],
                                     *[(f"wall@{_name(o)}", -1) for o in S], one=-(n - 1))))
            for e in DIRS:
                p.rule(f"t{e}", v_min1(aff(*[(f"e{e}@{_name(o)}", 1) for o in S])))
                p.rule(f"b{e}", v_min1(aff(*[(f"wall@{_name(o)}", 1) for o in N[e]])))
        with p.phase("LEAVE"):
            for e in DIRS:
                p.rule(f"l{e}", v_aff(aff((f"t{e}", 1), (f"b{e}", -1))))
        with p.phase("SRC"):
            src = v_min1(aff(*[(f"l{e}", 1) for e in DIRS]))
            p.rule("rL", src, "fits")
            p.rule("rR", src, "fits")
        with p.phase("WAVE"):
            sL = aff(up_rL=1, dn_rL=1, lf_rL=1, rR=1)
            sR = aff(up_rR=1, dn_rR=1, rt_rR=1, rL=1)
            p.rule("rL", v_min1(sL), "fits", "!rL")
            p.rule("rR", v_min1(sR), "fits", "!rR")
            p.rule("dL", v_copy("dL", 1), "fits", "!rL")
            p.rule("dR", v_copy("dR", 1), "fits", "!rR")
            p.add("nr", v_min1(sL), "fits", "!rL")
            p.add("nr", v_min1(sR), "fits", "!rR")
    with p.when("t_ctrl"):
        for a, b in zip(PHASES, PHASES[1:]):
            with p.phase(a):
                p.rule(f"P_{a}", [])
                p.rule(f"P_{b}", v_const(1))
        with p.phase("WAVE"):
            p.rule("started", v_const(1))
            p.rule("done", v_const(1), "started", "!nr_any")
    return p


def wall_grid(level: Level) -> np.ndarray:
    """RelaxedDistance.BuildWallGrid: cells of models that can never move."""
    w = np.zeros((level.height, level.width), dtype=bool)
    for m in level.models:
        weight, _, alive = m.params
        if not alive and weight >= FIXED and not m.goal_out:
            for dx, dy in m.cells:
                x, y = m.x + dx, m.y + dy
                if 0 <= x < level.width and 0 <= y < level.height:
                    w[y, x] = True
    return w


def embed(prog: Prog, level: Level):
    F = prog.fields
    W, H = level.width, level.height
    n = 2 + W * H
    x = np.zeros((n, len(F)))
    x[:, F["one"]] = 1
    x[0, F["t_sink"]] = 1
    x[1, F["t_ctrl"]] = 1
    x[1, F["P_FIT"]] = 1
    walls = wall_grid(level)
    cells = np.arange(2, n)
    nb = {}
    for i, (yy, xx) in enumerate(np.ndindex(H, W)):
        t = 2 + i
        x[t, F["t_cell"]] = 1
        x[t, F["cx"]], x[t, F["cy"]] = xx + 2, yy + 2
        x[t, F["c2"]] = (xx + 2) ** 2 + (yy + 2) ** 2
        x[t, F["wall"]] = walls[yy, xx]
        x[t, F["inroom"]] = 1
        x[t, F["eL"]], x[t, F["eR"]] = xx == 0, xx == W - 1
        x[t, F["eU"]], x[t, F["eD"]] = yy == 0, yy == H - 1
    for h in prog.heads:
        if h.kind == "neighbor":
            dx, dy = h.params["dx"], h.params["dy"]
            idx = np.zeros(len(cells), dtype=np.int64)
            for i, (yy, xx) in enumerate(np.ndindex(H, W)):
                X2, Y2 = xx + dx, yy + dy
                idx[i] = 2 + Y2 * W + X2 if 0 <= X2 < W and 0 <= Y2 < H else 0
            nb[(dx, dy)] = idx
    geo = Geometry(n=n, ctrl=1, sink=0, cells=cells, model_tok=np.zeros(1, dtype=np.int64), neighbor=nb,
                   by_type={"t_cell": cells, "t_model": np.zeros(0, dtype=np.int64),
                            "t_ctrl": np.array([1]), "t_sink": np.array([0])})
    return x, geo


def run(block, level: Level, dense: bool = False, cap: int = 100000):
    """Returns (distance array [H, W, 2] with -1 = unreachable, loops)."""
    prog = block.prog
    F = prog.fields
    x, geo = embed(prog, level)
    loops = 0
    while x[geo.ctrl, F["done"]] < 0.5 and loops < cap:
        if dense:
            x = block.step_dense(x)
        else:
            ph = max(PHASES, key=lambda q: x[geo.ctrl, F[f"P_{q}"]])
            x = block.step_fast(x, geo, ph)
        loops += 1
    W, H = level.width, level.height
    out = np.full((H, W, 2), -1, dtype=np.int64)
    c = x[geo.cells]
    for f, col in (("L", 0), ("R", 1)):
        r = c[:, F[f"r{f}"]] > 0.5
        d = np.rint(c[:, F[f"d{f}"]]).astype(np.int64)
        out[..., col] = np.where(r, d, -1).reshape(H, W)
    return out, loops
