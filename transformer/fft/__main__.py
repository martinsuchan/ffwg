"""Command line: python -m fft <command> (run from the transformer/ folder).

  verify [levels...|--all] [--walks K --length L --seed S] [--jobs N] [--keep-going]
        physics transformer vs `ffsolve trace`, move by move
  distance [levels...|--all]
        distance transformer vs RelaxedDistance.ToExit
  wave [micro levels...|--all] [--jobs N] [--max-states N]
        solve micro levels inside the network (one token per candidate state)
  astar <level> [--jobs N] [--seconds S]
        A* with the physics transformer as engine and the distance transformer as estimate
  weights
        weight counts of the compiled blocks
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from concurrent.futures import ProcessPoolExecutor, as_completed

from . import level as L
from .jobs import _distance_one, _verify_one

SKIP = {"windoze", "windoze-bonus"}      # scripted levels with extra fish and output plugs


def main(argv=None):
    ap = argparse.ArgumentParser(prog="fft")
    sub = ap.add_subparsers(dest="cmd", required=True)
    v = sub.add_parser("verify")
    v.add_argument("levels", nargs="*")
    v.add_argument("--all", action="store_true")
    v.add_argument("--walks", type=int, default=0)
    v.add_argument("--length", type=int, default=200)
    v.add_argument("--seed", type=int, default=1)
    v.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) - 2))
    v.add_argument("--keep-going", action="store_true")
    v.add_argument("--json", help="write per-level results here")
    d = sub.add_parser("distance")
    d.add_argument("levels", nargs="*")
    d.add_argument("--all", action="store_true")
    d.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) - 2))
    w = sub.add_parser("wave")
    w.add_argument("levels", nargs="*")
    w.add_argument("--all", action="store_true")
    w.add_argument("--jobs", type=int, default=None)
    w.add_argument("--max-states", type=int, default=60000)
    s_ = sub.add_parser("astar")
    s_.add_argument("level")
    s_.add_argument("--jobs", type=int, default=None)
    s_.add_argument("--seconds", type=float, default=None)
    s_.add_argument("--batch", type=int, default=64)
    sub.add_parser("weights")
    a = ap.parse_args(argv)

    if a.cmd == "wave":
        from . import solve_wave as S
        names = L.micro_levels() if a.all else a.levels
        for n in names:
            try:
                lvl = L.load(n)
                mov, states = S.candidate_states(lvl, limit=50_000_000)
                if len(states) > a.max_states:
                    print(f"SKIP   {n:<20} {len(states):>12,} candidate states (> --max-states)", flush=True)
                    continue
                r = S.solve(n, jobs=a.jobs, log=None)
                got = None if r["moves"] is None else len(r["moves"])
                tag = "OK" if got == r["expect"] else "DIFF"
                print(f"{tag:<6} {n:<20} {r['states']:>8,} states  {got} moves (expect {r['expect']})  "
                      f"physics {r['physics_loops']:,} loops, wave {r['wave_loops']} loops, {r['seconds']:.0f}s  "
                      f"{r['moves'] or ''}", flush=True)
            except Exception as e:  # noqa: BLE001
                print(f"ERROR  {n:<20} {type(e).__name__}: {e}", flush=True)
        return 0
    if a.cmd == "astar":
        from . import astar as A
        r = A.astar(a.level, jobs=a.jobs, seconds=a.seconds, batch=a.batch)
        print(r)
        return 0

    if a.cmd == "weights":
        from . import distance as D, physics as P
        print("physics ", P.build().compile().weight_counts())
        for kind, shape in (("small", [(0, 0), (1, 0), (2, 0)]),
                            ("big", [(x, y) for y in range(2) for x in range(4)])):
            print(f"distance/{kind}", D.build(shape).compile().weight_counts())
        return 0

    levels = [n for n in L.all_levels() if n not in SKIP] if a.all else a.levels
    t0 = time.time()
    if a.cmd == "verify":
        if a.walks == 0:
            levels = [n for n in levels if os.path.exists(os.path.join(L.REPO, "legacy", "solution", n + ".lua"))]
        results = []
        with ProcessPoolExecutor(max_workers=a.jobs) as ex:
            futs = {ex.submit(_verify_one, (n, a.walks, a.length, a.seed, a.keep_going)): n for n in levels}
            for f in as_completed(futs):
                r = f.result()
                results.append(r)
                if "error" in r:
                    print(f"ERROR  {r['level']:<14} {r['error']}", flush=True)
                else:
                    tag = "OK" if r["mismatches"] == 0 else "DIFF"
                    lpm = r["loops"] / max(1, r["moves"])
                    print(f"{tag:<6} {r['level']:<14} {r['moves']:6d} moves {lpm:7.1f} loops/move "
                          f"{r['seconds']:7.1f}s" + (f"  first: {r['first']}" if r["first"] else ""), flush=True)
        ok = sum(1 for r in results if r.get("mismatches") == 0)
        moves = sum(r.get("moves", 0) for r in results)
        print(f"\n{ok}/{len(results)} levels match, {moves} moves, {time.time() - t0:.0f}s")
        if a.json:
            with open(a.json, "w", encoding="utf-8") as f:
                json.dump(results, f, indent=1, default=str)
        return 0 if ok == len(results) else 1
    if a.cmd == "distance":
        bad = 0
        with ProcessPoolExecutor(max_workers=a.jobs) as ex:
            for f in as_completed([ex.submit(_distance_one, n) for n in levels]):
                name, res = f.result()
                for kind, ok, nbad, loops in res:
                    bad += not ok
                    print(f"{'OK' if ok else 'DIFF':<5} {name:<14} {kind:<11} {loops:4d} loops"
                          + ("" if ok else f"  {nbad} cells differ"), flush=True)
        print(f"\n{'all match' if bad == 0 else f'{bad} fields differ'}, {time.time() - t0:.0f}s")
        return 0 if bad == 0 else 1
    return 2


if __name__ == "__main__":
    sys.exit(main())
