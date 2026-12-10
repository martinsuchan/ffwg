"""Stage 3b: A* outside, the transformers inside.

Every successor comes from the physics transformer (Stage 1); the estimate is
the sum of both fish's walls-only exit distances from the distance transformer
(Stage 2), which is admissible (solver/src/FishFillets.Search/RelaxedDistance.cs
says why). Expansion is batched: all open nodes with the current smallest f
(up to `batch`) are expanded together on a process pool. With a consistent
estimate that keeps A* optimal.

This is the honest way to put a transformer to work on real levels: the
network is the world model and the heuristic, the search stays a search. It
also measures what that costs next to the C# engine.
"""

from __future__ import annotations

import heapq
import os
import time
from concurrent.futures import ProcessPoolExecutor

import numpy as np

from . import distance as D
from . import level as L

MOVES = "udlrUDLR"
_W = {}


def _init(name):
    from . import physics as P
    lvl = L.load(name)
    prog = P.build()
    _W.update(P=P, lvl=lvl, blk=prog.compile(), board=P.Board(prog, lvl))


def _expand(states):
    P, blk, board = _W["P"], _W["blk"], _W["board"]
    out, loops = [], 0
    for st in states:
        row = []
        for mv in MOVES:
            ok, nxt, n, _ = P.run_move(blk, board, st, mv)
            loops += n
            row.append((ok, nxt))
        out.append(row)
    return out, loops


def heuristic_fields(level):
    fields = {}
    for mi, _ in level.units():
        out, _ = D.run(D.build(level.models[mi].cells).compile(), level)
        fields[mi] = out
    return fields


def h_of(level, fields, st):
    h = 0
    for mi, f in fields.items():
        x, y, left, alive, out, lost, death = st[mi]
        goal = level.models[mi].goal
        if not alive and goal in ("goal_escape", "goal_alive"):
            return None                       # a dead fish can never satisfy its goal
        if out or goal not in ("goal_escape", "goal_out"):
            continue                          # out already, or need not leave (goal_alive)
        if 0 <= x < level.width and 0 <= y < level.height:
            d = f[y, x, 0 if left else 1]
            if d < 0:
                return None
            h += int(d)
    return h


def solved(level, st):
    for i, m in enumerate(level.models):
        g = m.goal
        if g == "goal_escape" and not (st[i][4] and st[i][3]):
            return False
        if g == "goal_out" and not st[i][4]:
            return False
        if g == "goal_alive" and not st[i][3]:
            return False
    return True


def key(st):
    return tuple(tuple(m) for m in st)


def start_state(level):
    return [[m.x, m.y, int(m.is_left), int(m.params[2]), 0, 0, 0] for m in level.models]


def astar(name, start=None, jobs=None, batch=64, max_expansions=10_000_000, seconds=None, log=print):
    level = L.load(name)
    t0 = time.time()
    fields = heuristic_fields(level)
    st0 = start or start_state(level)
    h0 = h_of(level, fields, st0)
    g = {key(st0): 0}
    parent = {key(st0): (None, "")}
    open_ = [(h0, 0, 0, key(st0))]
    states = {key(st0): st0}
    counter = 1
    expanded = loops = 0
    jobs = jobs or max(1, (os.cpu_count() or 2) - 1)
    closed = set()
    with ProcessPoolExecutor(max_workers=jobs, initializer=_init, initargs=(name,)) as ex:
        while open_:
            fmin = open_[0][0]
            take = []
            while open_ and open_[0][0] == fmin and len(take) < batch:
                f, _, gg, k = heapq.heappop(open_)
                if k in closed or gg > g[k]:
                    continue
                if solved(level, states[k]):
                    moves = ""
                    while parent[k][0] is not None:
                        moves = parent[k][1] + moves
                        k = parent[k][0]
                    if log:
                        log(f"{name}: solved in {len(moves)} moves, {expanded:,} expansions, "
                            f"{loops:,} transformer loops, {time.time() - t0:.1f}s")
                    return dict(level=name, moves=moves, expanded=expanded, loops=loops,
                                seconds=time.time() - t0)
                closed.add(k)
                take.append(k)
            if not take:
                continue
            chunks = [take[i::jobs] for i in range(jobs) if take[i::jobs]]
            for ks, (rows, nl) in zip(chunks, ex.map(_expand, [[states[k] for k in ks] for ks in chunks])):
                loops += nl
                for k, row in zip(ks, rows):
                    expanded += 1
                    for mv, (ok, nxt) in zip(MOVES, row):
                        if not ok:
                            continue
                        h = h_of(level, fields, nxt)
                        if h is None:
                            continue
                        nk = key(nxt)
                        ng = g[k] + 1
                        if ng < g.get(nk, 1 << 30):
                            g[nk] = ng
                            parent[nk] = (k, mv)
                            states[nk] = nxt
                            heapq.heappush(open_, (ng + h, counter, ng, nk))
                            counter += 1
            if expanded >= max_expansions or (seconds and time.time() - t0 > seconds):
                break
            if log and expanded % 2000 < batch:
                log(f"  {expanded:,} expanded, f={fmin}, open {len(open_):,}, {time.time() - t0:.0f}s")
    if log:
        log(f"{name}: no solution found ({expanded:,} expansions, {time.time() - t0:.1f}s)")
    return dict(level=name, moves=None, expanded=expanded, loops=loops, seconds=time.time() - t0)
