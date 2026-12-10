"""Level loading: the solver's exported JSON (solver/levels/*.json) and the
micro levels of the solver's regression suite (*.lvl).

Model numbering follows the C# `Level`: models in file order (index i), then
the border. In the transformer a model's id is ``i + 1``; id 0 is "empty" and
id ``M + 1`` is the border (everything outside the room).
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
LEVELS_DIR = os.path.join(REPO, "solver", "levels")
MICRO_DIR = os.path.join(REPO, "solver", "tests", "FishFillets.Physics.Tests", "Micro", "Levels")

NONE, LIGHT, HEAVY, FIXED = 0, 1, 2, 3


@dataclass
class Model:
    kind: str
    x: int
    y: int
    cells: list          # [(dx, dy)] in mark order (row-major, as Shape.cs)
    goal: str
    is_left: bool

    @property
    def params(self):
        """(weight, power, alive) as Level.cs CreateParams."""
        k = self.kind
        if k == "fish_small":
            return LIGHT, LIGHT, True
        if k == "fish_big":
            return LIGHT, HEAVY, True
        if k == "item_light":
            return LIGHT, NONE, False
        if k == "item_heavy":
            return HEAVY, NONE, False
        if k == "item_fixed":
            return FIXED, NONE, False
        raise ValueError(f"unsupported model kind {k} (windoze extras and plugs are out of scope)")

    @property
    def goal_out(self) -> bool:
        return self.goal in ("goal_out", "goal_escape")

    @property
    def unit(self) -> str | None:
        return {"fish_small": "udlr", "fish_big": "UDLR"}.get(self.kind)


@dataclass
class Level:
    name: str
    width: int
    height: int
    models: list
    expect: int | None = None

    @property
    def max_extent(self) -> int:
        m = 1
        for md in self.models[1:] if self.models else []:
            for dx, dy in md.cells:
                m = max(m, dx + 1, dy + 1)
        return m

    def units(self):
        """[(model index, symbols)] in model order, as Level.Units."""
        return [(i, m.unit) for i, m in enumerate(self.models) if m.unit]


def parse_shape(text: str) -> list:
    cells, x, y = [], 0, 0
    for c in text:
        if c == "\n":
            y += 1
            x = 0
        elif c == "X":
            cells.append((x, y))
            x += 1
        else:
            x += 1
    return cells


def load_json(name_or_path: str) -> Level:
    path = name_or_path if name_or_path.endswith(".json") else os.path.join(LEVELS_DIR, name_or_path + ".json")
    with open(path, encoding="utf-8") as f:
        d = json.load(f)
    models = [Model(m["kind"], m["x"], m["y"], parse_shape(m["shape"]), m.get("goal", "goal_no"),
                    bool(m.get("isLeft", True))) for m in d["models"]]
    return Level(d["name"], d["width"], d["height"], models)


def load_micro(name_or_path: str) -> Level:
    path = name_or_path if name_or_path.endswith(".lvl") else os.path.join(MICRO_DIR, name_or_path + ".lvl")
    name = os.path.splitext(os.path.basename(path))[0]
    legend, mapl, expect = [], [], None
    with open(path, encoding="utf-8-sig") as f:
        for raw in f.read().replace("\r\n", "\n").split("\n"):
            line = raw.rstrip()
            if line.startswith("#"):
                body = line[1:].strip()
                if ":" not in body:
                    continue
                key, value = (s.strip() for s in body.split(":", 1))
                if len(key) == 1:
                    toks = value.split()
                    kind = toks[0]
                    fish = kind.startswith("fish_")
                    is_left, goal = True, ("goal_escape" if fish else "goal_no")
                    for t in toks[1:]:
                        if t == "<":
                            is_left = True
                        elif t == ">":
                            is_left = False
                        else:
                            goal = t
                    legend.append((key, kind, is_left, goal))
                elif key == "expect":
                    expect = None if value == "none" else int(value)
                continue
            if line:
                mapl.append(line)
    width, height = max(len(l) for l in mapl), len(mapl)
    cells: dict[str, list] = {}
    for y, row in enumerate(mapl):
        for x, c in enumerate(row):
            if c != ".":
                cells.setdefault(c, []).append((x, y))

    def model(kind, cs, is_left, goal):
        mx, my = min(c[0] for c in cs), min(c[1] for c in cs)
        rel = sorted(((cx - mx, cy - my) for cx, cy in cs), key=lambda p: (p[1], p[0]))
        return Model(kind, mx, my, rel, goal, is_left)

    models = []
    if "X" in cells:
        models.append(model("item_fixed", cells["X"], True, "goal_no"))
    for key, kind, is_left, goal in legend:
        models.append(model(kind, cells[key], is_left, goal))
    return Level(name, width, height, models, expect)


def load(name: str) -> Level:
    """A level by name: solver/levels JSON first, else a micro level."""
    if name.endswith(".lvl") or (not os.path.exists(os.path.join(LEVELS_DIR, name + ".json"))
                                 and os.path.exists(os.path.join(MICRO_DIR, name + ".lvl"))):
        return load_micro(name)
    return load_json(name)


def all_levels() -> list:
    out = []
    for fn in sorted(os.listdir(LEVELS_DIR)):
        if fn.endswith(".json") and fn not in ("index.json", "images.json"):
            with open(os.path.join(LEVELS_DIR, fn), encoding="utf-8") as f:
                d = json.load(f)
            if isinstance(d, dict) and "width" in d:
                out.append(fn[:-5])
    return out


def micro_levels() -> list:
    return sorted(fn[:-4] for fn in os.listdir(MICRO_DIR) if fn.endswith(".lvl"))
