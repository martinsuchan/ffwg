"""Worker functions for the process pool (importable under Windows spawn)."""

from __future__ import annotations

import os

from . import level as L


def _verify_one(args):
    name, walks, length, seed, keep = args
    from . import verify as V
    try:
        return V.verify_level(name, walks=walks, length=length, seed=seed, log=None, stop_on_error=not keep)
    except Exception as e:  # noqa: BLE001 - report and go on with the other levels
        return dict(level=name, error=f"{type(e).__name__}: {e}")


def _distance_one(name):
    import numpy as np
    from . import distance as D, verify as V
    lvl = L.load_json(name)
    tmp = os.path.join(os.environ.get("TEMP", "."), "fft-traces")
    os.makedirs(tmp, exist_ok=True)
    path = os.path.join(tmp, f"{name}-dist.jsonl")
    V.ffsolve(["trace", name, "--walks", "1", "--length", "0", "--distances"], path)
    _, _, dist = V.load_trace(path)
    res = []
    for mi, _ in lvl.units():
        truth = np.array(dist[mi]["d"]).reshape(lvl.height, lvl.width, 2)
        blk = D.build(lvl.models[mi].cells).compile()
        out, loops = D.run(blk, lvl)
        res.append((lvl.models[mi].kind, bool((out == truth).all()), int((out != truth).sum()), loops))
    return name, res
