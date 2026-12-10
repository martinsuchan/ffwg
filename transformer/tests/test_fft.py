"""Regression suite for transformer/ (stdlib unittest; run from transformer/):

    python -m unittest discover tests

The C#-backed checks (test_against_ffsolve_*) need the solver's Release build
(scripts\\build-solver.ps1) and are skipped without it.
"""

from __future__ import annotations

import os
import unittest

import numpy as np

from fft import distance as D
from fft import level as L
from fft import physics as P
from fft import verify as V
from fft.wsp import Geometry, Prog, aff, v_const, v_copy, v_eq, v_min1, v_pos

FFSOLVE = os.path.join(L.REPO, "solver", "src", "FishFillets.Cli", "bin", "Release", "net11.0", "ffsolve.dll")


def tiny_geo(n_cells):
    cells = np.arange(2, 2 + n_cells)
    return Geometry(n=2 + n_cells, ctrl=1, sink=0, cells=cells, model_tok=np.zeros(1, dtype=np.int64),
                    neighbor={}, by_type={"t_cell": cells, "t_model": np.zeros(0, dtype=np.int64),
                                          "t_ctrl": np.array([1]), "t_sink": np.array([0])})


class Gadgets(unittest.TestCase):
    """Each MLP gadget computes what it claims, on every input in range."""

    def run_prog(self, prog, rows):
        blk = prog.compile()
        F = prog.fields
        x = np.zeros((2 + len(rows), len(F)))
        x[:, F["one"]] = 1
        x[0, F["t_sink"]] = 1
        x[1, F["t_ctrl"]] = 1
        for i, r in enumerate(rows):
            x[2 + i, F["t_cell"]] = 1
            for k, v in r.items():
                x[2 + i, F[k]] = v
        return blk.step_dense(x), F

    def test_eq_pos_min1_and_gating(self):
        p = Prog()
        with p.when("t_cell"):
            p.rule("eq", v_eq(aff(a=1), aff(b=1)))
            p.rule("pos", v_pos(aff(a=1, b=-1)))
            p.rule("m1", v_min1(aff(a=1, b=1)))
            p.rule("g", v_copy("a", 5), "flag", "!b")       # gated copy
        rows = [dict(a=a, b=b, flag=f, g=7) for a in range(4) for b in range(4) for f in (0, 1)]
        x, F = self.run_prog(p, rows)
        for i, r in enumerate(rows):
            got = x[2 + i]
            self.assertEqual(got[F["eq"]], int(r["a"] == r["b"]))
            self.assertEqual(got[F["pos"]], int(r["a"] - r["b"] >= 1))
            self.assertEqual(got[F["m1"]], min(1, r["a"] + r["b"]))
            want = r["a"] + 5 if (r["flag"] and r["b"] == 0) else 7
            self.assertEqual(got[F["g"]], want)


class Distance(unittest.TestCase):
    def bfs(self, level, shape):
        """Plain BFS port of RelaxedDistance.ToExit for a fish (the oracle)."""
        walls = D.wall_grid(level)
        W, H = level.width, level.height
        fits = lambda x, y: all(0 <= x + dx < W and 0 <= y + dy < H and not walls[y + dy, x + dx]
                                for dx, dy in shape)
        def leaves(x, y):
            for ddx, ddy in ((-1, 0), (1, 0), (0, -1), (0, 1)):
                touch = any((ddx < 0 and x + a == 0) or (ddx > 0 and x + a == W - 1) or
                            (ddy < 0 and y + b == 0) or (ddy > 0 and y + b == H - 1) for a, b in shape)
                block = any(0 <= x + a + ddx < W and 0 <= y + b + ddy < H and walls[y + b + ddy, x + a + ddx]
                            for a, b in shape)
                if touch and not block:
                    return True
            return False
        d = np.full((H, W, 2), -1)
        q = []
        for y in range(H):
            for x in range(W):
                if fits(x, y) and leaves(x, y):
                    d[y, x] = 0
                    q += [(x, y, 0), (x, y, 1)]
        while q:
            nq = []
            for x, y, f in q:
                c = d[y, x, f] + 1
                preds = [(x, y + 1, f), (x, y - 1, f), (x, y, 1 - f)] + ([(x + 1, y, 0)] if f == 0 else [(x - 1, y, 1)])
                for px, py, pf in preds:
                    if 0 <= px < W and 0 <= py < H and fits(px, py) and d[py, px, pf] < 0:
                        d[py, px, pf] = c
                        nq.append((px, py, pf))
            q = nq
        return d

    def test_micro_levels_match_bfs(self):
        for name in ("swim-turn", "exit-detour", "push-chain", "detour-wedge"):
            lvl = L.load_micro(name)
            for mi, _ in lvl.units():
                shape = lvl.models[mi].cells
                out, _ = D.run(D.build(shape).compile(), lvl)
                self.assertTrue((out == self.bfs(lvl, shape)).all(), f"{name} model {mi}")

    def test_dense_equals_fast(self):
        lvl = L.load_micro("swim-turn")
        mi = lvl.units()[0][0]
        blk = D.build(lvl.models[mi].cells).compile()
        a, la = D.run(blk, lvl)
        b, lb = D.run(blk, lvl, dense=True)
        self.assertTrue((a == b).all())
        self.assertEqual(la, lb)


class Physics(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.prog = P.build()
        cls.blk = cls.prog.compile()

    def start(self, lvl):
        return [[m.x, m.y, int(m.is_left), int(m.params[2]), 0, 0, 0] for m in lvl.models]

    def test_dense_equals_fast_push_chain(self):
        lvl = L.load_micro("push-chain")
        board = P.Board(self.prog, lvl)
        st = self.start(lvl)
        for mv in "lrrrr":
            a = P.run_move(self.blk, board, st, mv)
            b = P.run_move(self.blk, board, st, mv, dense=True)
            self.assertEqual(a[:3], b[:3])
            self.assertEqual(np.abs(a[3] - b[3]).max(), 0.0)
            st = a[1]

    def test_push_chain_drops_both_items(self):
        # the micro level's own story: one push moves both items, both drop into the pit
        lvl = L.load_micro("push-chain")
        board = P.Board(self.prog, lvl)
        st = self.start(lvl)
        for mv in "rr":                 # swim up to the items, then push both
            ok, st, _, _ = P.run_move(self.blk, board, st, mv)
            self.assertEqual(ok, 1)
        self.assertEqual([st[2][:2], st[3][:2]], [[6, 3], [7, 3]])    # both at the pit's floor

    @unittest.skipUnless(os.path.exists(FFSOLVE), "needs the solver's Release build")
    def test_against_ffsolve_noground(self):
        r = V.verify_level("noground", block=self.blk, log=None)
        self.assertEqual(r["mismatches"], 0, r["first"])

    @unittest.skipUnless(os.path.exists(FFSOLVE), "needs the solver's Release build")
    def test_against_ffsolve_crushed_by_a_push(self):
        # duckie, random walk seed 7, walk 0 move 13: the small fish pushes an item onto
        # its own back (CheckDeadMove / IsOnHolderBacks), dies, and falls as a corpse with
        # everything above it. Solutions never die, so only random walks reach this.
        import tempfile
        lvl = L.load_json("duckie")
        board = P.Board(self.prog, lvl)
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "t.jsonl")
            V.ffsolve(["trace", "duckie", "--walks", "1", "--length", "14", "--seed", "7"], path)
            _, ws, _ = V.load_trace(path)
        n, bad, _ = V.check_walk(self.blk, board, ws[0])
        self.assertEqual(bad, [])
        self.assertEqual(ws[0][13][2][1][3], 0)          # the fish is dead in the trace


class WaveSolver(unittest.TestCase):
    def test_micro_optimum(self):
        from fft import solve_wave as S
        for name in ("exit-detour", "swim-turn", "sealed"):
            r = S.solve(name, jobs=2, log=None)
            if r["expect"] is None:
                self.assertIsNone(r["moves"], name)
            else:
                self.assertEqual(len(r["moves"]), r["expect"], name)


if __name__ == "__main__":
    unittest.main()
