"""Draw the game's world map with what is known about each level's shortest solution.

    python -I solver/report/render-level-map.py

Reads legacy/script/worldmap.lua (places and links), legacy/script/worlddesc.lua
(English titles) and solver/docs/ff1-results.csv (best known solutions, the solver's proofs and
the levels' numbers in the hall of fame); writes solver/docs/ff1-level-map.svg. Run it again after
ff1-results.csv changes.
"""
import csv
import re
from html import escape
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "legacy" / "script"
DOCS = ROOT / "solver" / "docs"

BOX_W, BOX_H, GAP = 172, 92, 16
SCALE_X, SCALE_Y = 4.7, 3.9
MARGIN, TOP, BOTTOM = 24, 92, 84

BRANCHES = {
    "Fish House": "#f2d57e", "Branch of the New Generation": "#f3b3c4", "Ship Wrecks": "#d9b48f",
    "Silver's Ship": "#c9ced6", "City In the Deep": "#9cc7ee", "UFO": "#b9a5e6", "UFO Exit": "#d9c9f5",
    "Coral reef": "#f5b08a", "Treasure Cave": "#e6cc4f", "Dump": "#b4cf8e", "Secret Computer": "#8fd3c8",
}
PROVEN, OPEN, UNKNOWN = "#1b6e2a", "#8a4b00", "#666666"


def lua_calls(path, function):
    """The argument lists of every call of `function`, comments left out."""
    text = re.sub(r"--[^\n]*", "", path.read_text(encoding="utf-8-sig"))
    for call in re.finditer(re.escape(function) + r"\s*\(([^()]*)\)", text):
        yield [a[1:-1] if a.startswith('"') else a
               for a in re.findall(r'"[^"]*"|[^\s,]+', call.group(1))]


def number(text):
    return int(text) if text else None


# Level -> its place, its parent and whether its branch is hidden at first.
nodes = {}
for parent, name, _, x, y, *rest in lua_calls(SCRIPT / "worldmap.lua", "branch_addNode"):
    nodes[name] = {"parent": parent, "x": int(x) * SCALE_X, "y": int(y) * SCALE_Y, "hidden": rest[:1] == ["true"]}
# The game writes a comma in a title as a semicolon.
titles = {a[0]: a[2].replace(";", ",") for a in lua_calls(SCRIPT / "worlddesc.lua", "worldmap_addDesc") if a[1] == "en"}
with open(DOCS / "ff1-results.csv", encoding="utf-8-sig", newline="") as f:
    results = {r["name"]: r for r in csv.DictReader(f, delimiter=";")}

# The game's dots are closer together than our boxes: push overlapping ones apart.
names = list(nodes)
for _ in range(5000):
    moved = False
    for i, a in enumerate(names):
        for b in names[i + 1:]:
            p, q = nodes[a], nodes[b]
            dx, dy = q["x"] - p["x"], q["y"] - p["y"]
            over_x, over_y = BOX_W + GAP - abs(dx), BOX_H + GAP - abs(dy)
            if over_x <= 0.01 or over_y <= 0.01:
                continue
            moved = True
            axis, over, d = ("x", over_x, dx) if over_x < over_y else ("y", over_y, dy)
            step = over / 2 * (1 if d >= 0 else -1)
            p[axis] -= step
            q[axis] += step
    if not moved:
        break
else:
    raise SystemExit("the boxes still overlap: raise SCALE_X or SCALE_Y")

left, top = min(n["x"] for n in nodes.values()), min(n["y"] for n in nodes.values())
for n in nodes.values():
    n["x"] = round(n["x"] - left + MARGIN)
    n["y"] = round(n["y"] - top + TOP)
W = max(n["x"] for n in nodes.values()) + BOX_W + MARGIN
H = max(n["y"] for n in nodes.values()) + BOX_H + BOTTOM

# The ending has no place on the game's map. It goes into the free spot nearest to the top centre.
spots = [(x, y) for y in range(TOP, H - BOTTOM - BOX_H + 1, 10) for x in range(MARGIN, W - MARGIN - BOX_W + 1, 10)
         if all(abs(n["x"] - x) >= BOX_W + GAP or abs(n["y"] - y) >= BOX_H + GAP for n in nodes.values())]
x, y = min(spots, key=lambda p: 3 * (p[1] - TOP) + abs(p[0] + BOX_W / 2 - W / 2))
nodes["ending"] = {"parent": "", "x": x, "y": y, "hidden": False}


def branch_of(name):
    return results[name]["branch"] or "Fish House"


def facts(name):
    """Best known length, who found it, the proven lower bound, and whether the best is proven."""
    r = results[name]
    fame = number(r["best"])
    ours = min((n for n in (number(r["bundled"]), number(r["our"])) if n is not None), default=None)
    record = ours is not None and fame is not None and ours < fame
    best = ours if record or fame is None else fame
    author = (f"our solver (hall of fame: {fame})" if record
              else "our solver (not in the hall of fame)" if fame is None else r["bestAuthor"])
    return best, author, number(r["bound"]), r["proven"] == "yes", record


svg = []
text = lambda x, y, size, body, extra="": svg.append(f'<text x="{x}" y="{y}" font-size="{size}"{extra}>{escape(body)}</text>')

for name, n in nodes.items():
    if not n["parent"]:
        continue
    p = nodes[n["parent"]]
    dash = ' stroke-dasharray="3 11"' if n["hidden"] else ""
    svg.append(f'<line x1="{p["x"] + BOX_W // 2}" y1="{p["y"] + BOX_H // 2}" x2="{n["x"] + BOX_W // 2}" '
               f'y2="{n["y"] + BOX_H // 2}" stroke="#8d8d8d" stroke-width="6" stroke-linecap="round"{dash}/>')

count = {"proven": 0, "record": 0}
for name, n in nodes.items():
    x, y = n["x"], n["y"]
    best, author, bound, proven, record = facts(name)
    count["proven"] += proven
    count["record"] += record
    if proven:
        status, color, share = f"{best} moves, proven shortest", PROVEN, 1.0
    elif bound:
        status, color, share = f"{best} known, proven ≥ {bound}", OPEN, bound / best
    else:
        status, color, share = f"{best} known, no bound yet", UNKNOWN, 0.0
    svg.append(f'<g><title>{escape(f"{name}: {titles.get(name, name)} ({branch_of(name)})")}</title>')
    svg.append(f'<rect x="{x}" y="{y}" width="{BOX_W}" height="{BOX_H}" rx="11" fill="{BRANCHES[branch_of(name)]}" '
               f'stroke="{PROVEN if proven else "#555"}" stroke-width="{3.5 if proven else 1.3}"/>')
    numbered = f'{results[name]["number"]} {name}' if results[name].get("number") else name
    text(x + 10, y + 21, 16, numbered, ' font-weight="700"')
    tag = "ENDING" if name == "ending" else "START" if not n["parent"] else "RECORD" if record else ""
    if tag:  # a pill on the top edge, clear of the numbered name
        w = 12 + len(tag) * 7
        svg.append(f'<rect x="{x + BOX_W - 12 - w}" y="{y - 8}" width="{w}" height="16" rx="8" fill="#fff" '
                   'stroke="#555" stroke-width="1.2"/>')
        text(x + BOX_W - 12 - w / 2, y + 4, 10, tag, ' font-weight="700" text-anchor="middle"')
    text(x + 10, y + 36, 10.5, titles.get(name, ""), ' fill="#333"')
    text(x + 10, y + 54, 11.5, status, f' font-weight="700" fill="{color}"')
    svg.append(f'<rect x="{x + 10}" y="{y + 61}" width="{BOX_W - 20}" height="7" rx="3.5" fill="#fff" opacity="0.75"/>')
    if share:
        svg.append(f'<rect x="{x + 10}" y="{y + 61}" width="{(BOX_W - 20) * share:.1f}" height="7" rx="3.5" fill="{color}"/>')
    text(x + 10, y + 82, 10, author, ' fill="#333"')
    svg.append("</g>")

# Legend.
y = H - 52
x = MARGIN
for branch, color in BRANCHES.items():
    svg.append(f'<rect x="{x}" y="{y}" width="16" height="16" rx="4" fill="{color}" stroke="#555"/>')
    text(x + 22, y + 13, 13, branch)
    x += 44 + round(len(branch) * 7.1)
y += 28
svg.append(f'<rect x="{MARGIN}" y="{y - 1}" width="16" height="16" rx="4" fill="#fff" stroke="{PROVEN}" stroke-width="3.5"/>')
text(MARGIN + 22, y + 13, 13, "proven shortest")
text(MARGIN + 150, y + 13, 13, "Bar: the proven lower bound as a share of the best known length. "
     "RECORD: shorter than the hall of fame. Dotted link: a branch hidden until the level before it is solved.")

header = [
    f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}" '
    'font-family="Segoe UI, Arial, sans-serif">',
    "<!-- Generated by solver/report/render-level-map.py; do not edit. -->",
    f'<rect width="{W}" height="{H}" fill="#fbfaf7"/>',
    f'<text x="{MARGIN}" y="36" font-size="24" font-weight="600">Fish Fillets level map: the shortest known solutions</text>',
    f'<text x="{MARGIN}" y="60" font-size="14" fill="#444">{len(nodes)} levels, {count["proven"]} with a proven shortest '
    f'solution, {count["record"]} where ours is shorter than the hall of fame. Solving a level opens the ones linked after it; '
    "the ending opens once every level is solved.</text>",
]
out = DOCS / "ff1-level-map.svg"
out.write_text("\n".join(header + svg + ["</svg>", ""]), encoding="utf-8", newline="\n")
print(f"wrote {out.relative_to(ROOT)}: {len(nodes)} levels, {count['proven']} proven, {count['record']} records, {W} x {H}")
