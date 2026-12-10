"""Move-by-move comparison of the physics transformer with the C# engine.

Ground truth comes from `ffsolve trace` (solver/src/FishFillets.Cli): the state
of every model after every move of a solution or of random walks. Each move is
one independent transformer run: embed (state before, move), loop until the
control token says done, read the state after out of the model tokens.
"""

from __future__ import annotations

import json
import os
import subprocess
import time

from . import level as L
from . import physics as P

SOLVER = os.path.join(L.REPO, "solver")


def ffsolve(args: list, out_path: str):
    exe = os.path.join(SOLVER, "src", "FishFillets.Cli", "bin", "Release", "net11.0", "ffsolve.dll")
    cmd = ["dotnet", exe] + args + ["--out", out_path]
    subprocess.run(cmd, check=True, capture_output=True, text=True)


def load_trace(path: str):
    """-> header, list of walks, each a list of (move, ok, state), distances {model: [...]}"""
    walks, dist, header = {}, {}, None
    with open(path, encoding="utf-8") as f:
        for line in f:
            d = json.loads(line)
            if "level" in d:
                header = d
            elif "distances" in d:
                dist[d["distances"]] = d
            else:
                walks.setdefault(d["walk"], []).append((d["move"], d["ok"], d["s"]))
    return header, [walks[k] for k in sorted(walks)], dist


def check_walk(block, board, walk, dense=False, stop_on_error=True, log=None):
    """Replays one walk; returns (moves checked, mismatches, total loops)."""
    bad, loops_total, n = [], 0, 0
    for i in range(1, len(walk)):
        move, ok, want = walk[i]
        before = walk[i - 1][2]
        got_ok, got, loops, _ = P.run_move(block, board, before, move, dense=dense)
        loops_total += loops
        n += 1
        if got_ok != int(ok) or got != want:
            diff = [(m, got[m], want[m]) for m in range(len(want)) if got[m] != want[m]]
            bad.append((i, move, got_ok, int(ok), diff))
            if log:
                log(f"  move {i} '{move}': ok {got_ok} want {int(ok)}; diffs {diff[:4]}")
            if stop_on_error:
                break
    return n, bad, loops_total


def verify_level(name, block=None, walks=0, length=200, seed=1, tmpdir=None, dense=False, log=print,
                 stop_on_error=True):
    lvl = L.load_json(name)
    prog = block.prog if block else P.build()
    block = block or prog.compile()
    board = P.Board(prog, lvl)
    tmpdir = tmpdir or os.path.join(os.environ.get("TEMP", "."), "fft-traces")
    os.makedirs(tmpdir, exist_ok=True)
    path = os.path.join(tmpdir, f"{name}-{'walks' if walks else 'sol'}-{seed}.jsonl")
    args = ["trace", name] + (["--walks", str(walks), "--length", str(length), "--seed", str(seed)] if walks else [])
    ffsolve(args, path)
    _, ws, _ = load_trace(path)
    t = time.time()
    tot_n, tot_bad, tot_loops = 0, [], 0
    for w in ws:
        n, bad, loops = check_walk(block, board, w, dense=dense, stop_on_error=stop_on_error, log=log)
        tot_n += n; tot_bad += bad; tot_loops += loops
        if bad and stop_on_error:
            break
    return dict(level=name, moves=tot_n, mismatches=len(tot_bad), loops=tot_loops,
                seconds=time.time() - t, first=tot_bad[0] if tot_bad else None)
