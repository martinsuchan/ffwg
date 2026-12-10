"""Weight-space programming for looped transformers.

A *program* is a set of named fields in the residual stream, attention heads
of a few fixed kinds, and MLP rules. `Prog.compile()` turns it into the exact
weights of ONE transformer block:

    x <- x + sum_h softmax((x Wq_h)(x Wk_h)^T) (x Wvo_h)      attention
    x <- x + relu(x W1) W2                                    MLP (no norm)

which is then applied in a loop. Nothing is trained: every weight is written by
the compiler from the program, and every neuron has a meaning.

Conventions
-----------
* Every token carries the field ``one`` = 1 (it plays the role of a bias) and
  exactly one type flag: ``t_sink``, ``t_ctrl``, ``t_model``, ``t_cell``.
* All fields hold non-negative integers (booleans are 0/1). Scratch fields are
  written by heads and cleared by the MLP in the same block, so a head's read
  is visible to the rules of that block only.
* Attention scores are sharp quadratics (the LoopedWSP trick
  ``-lam*|q-k|^2``) with lam = 1000, so in float64 every softmax is exactly
  one-hot, or an exact uniform average over tied keys.
* A rule ``target <- value  when  l1 and l2 ...`` becomes neurons
  ``relu(term_j - K*g)`` (output +coef_j) and ``relu(target - K*g)`` (output -1),
  where ``g`` = number of false literals. With g = 0 the target is replaced by
  the value; with g >= 1 every neuron is 0. All values must stay within [0, K].

Two executors run the same block: `dense` (the literal matrices) and `fast`
(the same function computed with index gathers and by skipping neurons whose
phase literal is off). `tests/test_wsp.py` checks they agree.
"""

from __future__ import annotations

from dataclasses import dataclass, field as dfield

import numpy as np

LAM = 1000.0
K_DEFAULT = 4096.0
TYPES = ("t_sink", "t_ctrl", "t_model", "t_cell")


def aff(*pairs, **kw) -> dict:
    """Affine form over fields: aff(('x', 2), one=-3) or aff(x=1)."""
    d: dict[str, float] = {}
    for k, v in pairs:
        d[k] = d.get(k, 0.0) + v
    for k, v in kw.items():
        d[k] = d.get(k, 0.0) + v
    return d


# ---------------------------------------------------------------- values --
# A value is a list of (coef, affine) terms meaning sum coef * relu(affine).

def v_const(c: float) -> list:
    return [(1.0, aff(one=c))] if c > 0 else []


def v_copy(f: str, add: float = 0.0) -> list:
    """The field's value (+add); requires value+add >= 0."""
    a = aff((f, 1.0))
    if add:
        a["one"] = add
    return [(1.0, a)]


def v_aff(a: dict) -> list:
    """An affine form that is known to be >= 0 whenever the rule fires."""
    return [(1.0, dict(a))]


def v_eq(a: dict, b: dict) -> list:
    """1 if the integer affines a and b are equal, else 0 (a bump on a-b)."""
    d = dict(a)
    for k, v in b.items():
        d[k] = d.get(k, 0.0) - v
    p1 = dict(d); p1["one"] = p1.get("one", 0.0) + 1.0
    m1 = dict(d); m1["one"] = m1.get("one", 0.0) - 1.0
    return [(1.0, p1), (-2.0, dict(d)), (1.0, m1)]


def v_pos(a: dict) -> list:
    """1 if the integer affine a >= 1, else 0 (relu(a) - relu(a-1))."""
    m1 = dict(a); m1["one"] = m1.get("one", 0.0) - 1.0
    return [(1.0, dict(a)), (-1.0, m1)]


def v_min1(a: dict) -> list:
    """min(1, a) for an integer affine a >= 0."""
    return v_pos(a)


def lit(s: str) -> tuple[str, bool]:
    return (s[1:], False) if s.startswith("!") else (s, True)


@dataclass
class Rule:
    target: str
    value: list
    when: tuple
    K: float
    hold: bool = True
    phase: str | None = None
    note: str = ""


@dataclass
class Head:
    kind: str
    q: list            # affine dicts over query fields
    k: list            # affine dicts over key fields
    reads: dict        # src field -> dst field
    params: dict = dfield(default_factory=dict)


class Prog:
    def __init__(self, name: str = "prog", K: float = K_DEFAULT):
        self.name = name
        self.K = K                       # default bound on every rule's values
        self.fields: dict[str, int] = {}
        self.scratch: list[str] = []
        self.heads: list[Head] = []
        self.rules: list[Rule] = []
        self.phases: list[str] = []
        self._phase_ctx: str | None = None
        self._when_ctx: tuple = ()
        for f in ("one",) + TYPES:
            self.f(f)

    # ------------------------------------------------------------ fields --
    def f(self, name: str) -> str:
        if name not in self.fields:
            self.fields[name] = len(self.fields)
        return name

    def s(self, name: str) -> str:
        """Declare a scratch field (head output, cleared every block)."""
        self.f(name)
        if name not in self.scratch:
            self.scratch.append(name)
        return name

    def phase(self, name: str):
        if name not in self.phases:
            self.phases.append(name)
        prog = self

        class _Ctx:
            def __enter__(self_):
                self_.saved = prog._phase_ctx
                prog._phase_ctx = name

            def __exit__(self_, *a):
                prog._phase_ctx = self_.saved

        return _Ctx()

    def when(self, *lits):
        prog = self

        class _Ctx:
            def __enter__(self_):
                self_.saved = prog._when_ctx
                prog._when_ctx = prog._when_ctx + tuple(lits)

            def __exit__(self_, *a):
                prog._when_ctx = self_.saved

        return _Ctx()

    # ------------------------------------------------------------- rules --
    def rule(self, target: str, value: list, *when: str, K: float | None = None,
             hold: bool = True, note: str = ""):
        """target <- value  when all literals hold (in the current phase)."""
        K = self.K if K is None else K
        self.f(target)
        lits = tuple(self._when_ctx) + tuple(when)
        ph = self._phase_ctx
        if ph is not None:
            lits = (f"ph_{ph}",) + lits
        for l in lits:
            self.f(lit(l)[0])
        for _, a in value:
            for k in a:
                self.f(k)
        self.rules.append(Rule(target, value, lits, K, hold, ph, note))

    def add(self, target: str, value: list, *when: str, K: float | None = None, note: str = ""):
        """target += value when ... (no hold neuron: for counters that are cleared elsewhere)."""
        self.rule(target, value, *when, K=K, hold=False, note=note)

    # ------------------------------------------------------------- heads --
    def _reads(self, reads: dict) -> dict:
        for src, dst in reads.items():
            self.f(src)
            self.s(dst)
        return reads

    def head_neighbor(self, dx: int, dy: int, reads: dict, name: str = ""):
        """Cells read the cell at (x+dx, y+dy); the sink if there is none."""
        L = LAM
        q = [aff(cx=2 * L, one=2 * L * dx), aff(cy=2 * L, one=2 * L * dy), aff(one=-L),
             aff(c2=-L, cx=-2 * L * dx, cy=-2 * L * dy, one=-L * (dx * dx + dy * dy)),
             aff(one=-4 * L), aff(one=-0.5 * L)]
        k = [aff(cx=1), aff(cy=1), aff(c2=1), aff(t_cell=1), aff(t_model=1, t_ctrl=1), aff(t_sink=1)]
        for n in ("cx", "cy", "c2"):
            self.f(n)
        self.heads.append(Head("neighbor", q, k, self._reads(reads), dict(dx=dx, dy=dy, name=name)))

    def head_occupant(self, reads: dict):
        """Cells read the model token whose id equals their `occ`."""
        L = LAM
        q = [aff(occ=2 * L), aff(one=-L), aff(one=-4 * L)]
        k = [aff(mid=1), aff(mid2=1), aff(t_cell=1, t_ctrl=1, t_sink=1)]
        for n in ("occ", "mid", "mid2"):
            self.f(n)
        self.heads.append(Head("occupant", q, k, self._reads(reads)))

    def head_model_any(self, flag: str, dst: str):
        """Models read 1 if any of their cells (occ == mid) has `flag`, else 0."""
        L = LAM
        q = [aff(mid=4 * L), aff(one=-2 * L), aff(one=L), aff(one=-4 * L), aff(mid2=2 * L, one=-0.5 * L)]
        k = [aff(occ=1), aff(occ2=1), aff((flag, 1)), aff(t_model=1, t_ctrl=1), aff(t_sink=1)]
        for n in ("occ", "occ2", "mid", "mid2"):
            self.f(n)
        self.heads.append(Head("model_any", q, k, self._reads({flag: dst}), dict(flag=flag)))

    def head_match(self, qcode: list, qcode2: str, kcode: list, kcode2: str, reads: dict,
                   tok: str = "t_cell", name: str = ""):
        """Tokens of type `tok` read the token (same type) whose code equals theirs:
        score -lam*|q-k|^2 over the code vectors, the sink (-lam/2) if none matches.
        `qcode2`/`kcode2` hold the squared norms (sum of squares) of the codes."""
        L = LAM
        others = {t: 1 for t in TYPES if t not in (tok, "t_sink")}
        q = [aff((c, 2 * L)) for c in qcode] + [aff(one=-L), aff((qcode2, -L)), aff(one=-4 * L), aff(one=-0.5 * L)]
        k = [aff((c, 1)) for c in kcode] + [aff((kcode2, 1)), aff(**{tok: 1}), aff(**others), aff(t_sink=1)]
        for c in list(qcode) + list(kcode) + [qcode2, kcode2]:
            self.f(c)
        self.heads.append(Head("match", q, k, self._reads(reads),
                               dict(qcode=list(qcode), kcode=list(kcode), tok=tok, name=name)))

    def head_bcast(self, reads: dict):
        """Every token reads the control token."""
        self.heads.append(Head("bcast", [aff(one=LAM)], [aff(t_ctrl=1)], self._reads(reads)))

    def head_ctrl_any(self, flag: str, dst: str, over: str = "t_model"):
        """The control token reads the max of `flag` over tokens of one type (0 if none set)."""
        others = [t for t in TYPES if t != over]
        q = [aff(one=LAM), aff(one=-4 * LAM)]
        k = [aff((flag, 1)), aff(**{t: 1 for t in others})]
        self.heads.append(Head("ctrl_any", q, k, self._reads({flag: dst}), dict(flag=flag, over=over)))

    def head_ctrl_flagged(self, flag: str, reads: dict):
        """The control token reads fields of the model that has `flag` (values must be pre-gated)."""
        q = [aff(one=LAM), aff(one=-4 * LAM)]
        k = [aff((flag, 1)), aff(t_cell=1, t_ctrl=1, t_sink=1)]
        self.heads.append(Head("ctrl_flagged", q, k, self._reads(reads), dict(flag=flag)))

    def head_ctrl_minid(self, flag: str, dst: str):
        """The control token reads the smallest `mid` among models with `flag` (0 = none:
        the null model, id 0, never has it)."""
        big, mu = 1.0e6, 1.0e3
        q = [aff(one=big), aff(one=-mu), aff(one=-8 * big)]
        k = [aff((flag, 1)), aff(mid=1), aff(t_cell=1, t_ctrl=1, t_sink=1)]
        self.heads.append(Head("ctrl_minid", q, k, self._reads({"mid": dst}), dict(flag=flag)))

    # ----------------------------------------------------------- compile --
    def compile(self) -> "Block":
        return Block(self)


def _vec(a: dict, fields: dict, D: int) -> np.ndarray:
    v = np.zeros(D)
    for k, c in a.items():
        v[fields[k]] += c
    return v


class Block:
    """The compiled weights of one looped block, plus both executors."""

    def __init__(self, prog: Prog):
        self.prog = prog
        F = prog.fields
        D = len(F)
        self.D = D
        self.F = F
        # attention
        self.Wq, self.Wk, self.Wvo = [], [], []
        for h in prog.heads:
            dk = len(h.q)
            Wq = np.zeros((D, dk)); Wk = np.zeros((D, dk))
            for j in range(dk):
                Wq[:, j] = _vec(h.q[j], F, D)
                Wk[:, j] = _vec(h.k[j], F, D)
            Wvo = np.zeros((D, D))
            for src, dst in h.reads.items():
                Wvo[F[src], F[dst]] = 1.0
            self.Wq.append(Wq); self.Wk.append(Wk); self.Wvo.append(Wvo)
        # MLP neurons
        ins, outs, phases, ttypes = [], [], [], []
        for s in prog.scratch:               # clear every scratch field
            ins.append(aff((s, 1.0))); outs.append([(s, -1.0)]); phases.append(None); ttypes.append("clear")
        for r in prog.rules:
            tt = next((lit(l)[0] for l in r.when if lit(l)[1] and lit(l)[0] in TYPES), None)
            g = aff()
            for l in r.when:
                name, pol = lit(l)
                if pol:
                    g["one"] = g.get("one", 0.0) + 1.0
                    g[name] = g.get(name, 0.0) - 1.0
                else:
                    g[name] = g.get(name, 0.0) + 1.0
            def gated(a):
                d = dict(a)
                for k, v in g.items():
                    d[k] = d.get(k, 0.0) - r.K * v
                return d
            for coef, a in r.value:
                ins.append(gated(a)); outs.append([(r.target, coef)]); phases.append(r.phase); ttypes.append(tt)
            if r.hold:
                ins.append(gated(aff((r.target, 1.0)))); outs.append([(r.target, -1.0)]); phases.append(r.phase)
                ttypes.append(tt)
        H = len(ins)
        self.H = H
        self.W1 = np.zeros((D, H)); self.W2 = np.zeros((H, D))
        for j, (a, o) in enumerate(zip(ins, outs)):
            self.W1[:, j] = _vec(a, F, D)
            for t, c in o:
                self.W2[j, F[t]] += c
        self.neuron_phase = phases
        self.neuron_type = ttypes
        # fast executor: per phase, groups of neurons by token type, restricted to the
        # input columns they read and the output columns they write. Neurons gated by
        # another phase or token type are exactly 0 (their gate is >= 1), so skipping
        # them computes the same function.
        self.clear_cols = np.array([F[s] for s in prog.scratch], dtype=np.int64)
        self.fast_groups = {}
        for ph in list(prog.phases) + [None]:
            groups = []
            for tt in (None, "t_cell", "t_model", "t_ctrl"):
                idx = [j for j in range(H) if ttypes[j] == tt and (phases[j] is None or phases[j] == ph or ph is None)]
                if not idx:
                    continue
                idx = np.array(idx, dtype=np.int64)
                W1g, W2g = self.W1[:, idx], self.W2[idx, :]
                cin = np.nonzero(np.abs(W1g).sum(axis=1))[0]
                cout = np.nonzero(np.abs(W2g).sum(axis=0))[0]
                groups.append((tt, W1g[cin].copy(), W2g[:, cout].copy(), cin, cout))
            self.fast_groups[ph] = groups
        self.head_idx = [(np.array([F[s] for s in h.reads], dtype=np.int64),
                          np.array([F[d] for d in h.reads.values()], dtype=np.int64)) for h in prog.heads]

    # ------------------------------------------------------------ counts --
    def weight_counts(self) -> dict:
        mats = self.Wq + self.Wk + self.Wvo + [self.W1, self.W2]
        total = sum(m.size for m in mats)
        nonzero = sum(int(np.count_nonzero(m)) for m in mats)
        return dict(D=self.D, heads=len(self.Wq), neurons=self.H, total=total, nonzero=nonzero)

    # ------------------------------------------------------------- dense --
    def step_dense(self, x: np.ndarray) -> np.ndarray:
        out = np.zeros_like(x)
        for Wq, Wk, Wvo in zip(self.Wq, self.Wk, self.Wvo):
            s = (x @ Wq) @ (x @ Wk).T
            s -= s.max(axis=1, keepdims=True)
            a = np.exp(s)
            a /= a.sum(axis=1, keepdims=True)
            out += a @ (x @ Wvo)
        x = x + out
        return x + np.maximum(x @ self.W1, 0.0) @ self.W2

    # -------------------------------------------------------------- fast --
    def step_fast(self, x: np.ndarray, geo: "Geometry", phase: str | None) -> np.ndarray:
        """The same block, computed with gathers. `geo` holds the board's index maps."""
        F = self.F
        out = np.zeros_like(x)
        cells = geo.cells
        for h, (src, dst) in zip(self.prog.heads, self.head_idx):
            k = h.kind
            if k == "neighbor":
                nb = geo.neighbor[(h.params["dx"], h.params["dy"])]
                out[cells[:, None], dst[None, :]] += x[nb[:, None], src[None, :]]
            elif k == "occupant":
                tok = geo.model_tok[np.rint(x[cells, F["occ"]]).astype(np.int64)]
                out[cells[:, None], dst[None, :]] += x[tok[:, None], src[None, :]]
            elif k == "model_any":
                occ = np.rint(x[cells, F["occ"]]).astype(np.int64)
                res = np.zeros(len(geo.model_tok))
                np.maximum.at(res, occ, x[cells, src[0]])
                out[geo.model_tok, dst[0]] += res
            elif k == "match":
                toks = geo.by_type[h.params["tok"]]
                qc = np.rint(x[np.ix_(toks, [F[c] for c in h.params["qcode"]])]).astype(np.int64)
                kc = np.rint(x[np.ix_(toks, [F[c] for c in h.params["kcode"]])]).astype(np.int64)
                index = {tuple(r): t for r, t in zip(kc.tolist(), toks.tolist())}
                hit = np.array([index.get(tuple(r), geo.sink) for r in qc.tolist()], dtype=np.int64)
                out[toks[:, None], dst[None, :]] += x[hit[:, None], src[None, :]]
            elif k == "bcast":
                out[:, dst] += x[geo.ctrl, src]
            elif k == "ctrl_any":
                toks = geo.by_type[h.params["over"]]
                out[geo.ctrl, dst[0]] += x[toks, src[0]].max() if len(toks) else 0.0
            elif k == "ctrl_flagged":
                fl = x[geo.model_tok, F[h.params["flag"]]]
                sel = geo.model_tok[fl > 0.5] if (fl > 0.5).any() else geo.model_tok
                out[geo.ctrl, dst] += x[sel[:, None], src[None, :]].mean(axis=0)
            elif k == "ctrl_minid":
                fl = x[geo.model_tok, F[h.params["flag"]]]
                mid = x[geo.model_tok, F["mid"]]
                sel = fl > 0.5
                out[geo.ctrl, dst[0]] += mid[sel].min() if sel.any() else mid.min()
            else:
                raise ValueError(k)
        x = x + out
        y = x.copy()
        c = self.clear_cols
        y[:, c] -= np.maximum(x[:, c], 0.0)
        for tt, W1g, W2g, cin, cout in self.fast_groups.get(phase, self.fast_groups[None]):
            rows = geo.by_type[tt] if tt else slice(None)
            h = np.maximum(x[rows][:, cin] @ W1g, 0.0)
            if tt:
                y[rows[:, None], cout[None, :]] += h @ W2g
            else:
                y[:, cout] += h @ W2g
        return y


@dataclass
class Geometry:
    """Token index maps of one board, for the fast executor (and the embedding)."""
    n: int
    ctrl: int
    sink: int
    cells: np.ndarray            # token index of every cell token
    model_tok: np.ndarray        # model id -> token index
    neighbor: dict               # (dx, dy) -> token index read by each cell (sink if none)
    by_type: dict                # type flag -> token indices
