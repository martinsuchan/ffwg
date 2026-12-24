"""Compare our solutions with the hall of fame and draw the campaign map.

Usage:  python ff2/tools/render_results.py

Reads ff2/solutions/, ff2/levels/ (extract_levels.py) and docs/ff2-best-results.csv. Writes
docs/ff2-results.csv, docs/ff2-results.xlsx (needs openpyxl) and docs/ff2-level-map.svg. Do
not edit those by hand.

The columns follow the first game's table (solver/docs/ff1-results.xlsx). "bundled" is the best
solution we have, the one in ff2/solutions, as the first game's is the one in legacy/solution.
"bound %" is the bound as a share of the shortest solution known; "time" and "memory" are what
the proof took, or, marked ~, what an exact search would need to reach that solution, carried
from the bound at the growth per move its search measured. Orders of magnitude, not schedules.
"""
import csv, glob, json, math, os
from datetime import date
from html import escape

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
DOCS = os.path.join(ROOT, "docs")
SPECIES = {"small_fish": "small fish", "big_fish": "big fish", "small_crab": "small crab",
           "big_crab": "big crab", "seahorse": "seahorse", "sea_turtle": "turtle", "snail": "snail"}
COLUMNS = ["number", "chapter", "room", "best", "bundled", "width", "height",
           "items", "stars", "critters", *SPECIES.values(), "proven", "bound", "bound %",
           "method", "expanded", "stored", "time", "memory", "status", "recorded"]
PROVEN, EQUAL, BETTER, LONGER, PARTIAL, NONE = (
    "proven shortest", "equals the record", "better than the record", "longer than the record",
    "not all stars", "no solution")
COLORS = {PROVEN: "#2e7d4f", EQUAL: "#7fbf8e", BETTER: "#2f6fb5", LONGER: "#e6c35c",
          PARTIAL: "#d98a4b", NONE: "#b9bfc6"}
# Column titles in both files, where they differ from the keys.
TITLES = {"number": "#"}


def solution(level):
    """Head of the solution file: numbers, and the search behind the bound."""
    path = os.path.join(ROOT, "solutions", f"{level['number']:03}_{level['name']}.txt")
    if not os.path.exists(path):
        return {}
    with open(path, encoding="utf-8") as fh:
        head = fh.read().split("\n\n")[0]
    out = {}
    for key, value in (line.split(": ", 1) for line in head.split("\n")):
        if key == "search":
            # "1 expanded, 2 stored, 3.4 s, 5 bytes, growth 1.0584", and ", by layers" or not
            out["method"] = "A*"
            for part in value.split(", "):
                a, b = part.split(" ", 1)
                if a == "by":
                    out["method"] = b
                else:
                    out[a if a == "growth" else b] = float(b if a == "growth" else a)
        elif key == "recorded":
            out[key] = value
        elif key != "room":
            out[key] = int(value.split(" ")[0])
    return out


def fixed(value):
    """One decimal below 10, whole numbers above."""
    return f"{value:.1f}" if value < 10 else f"{value:.0f}"


def memory(size):
    mb = size / 2**20
    gb, tb = mb / 1024, mb / 2**20
    if tb >= 1024:
        return "> 1 PB"
    if tb >= 1:
        return f"{fixed(tb)} TB"
    if gb >= 1:
        return f"{fixed(gb)} GB"
    return f"{max(round(mb), 1)} MB"


def duration(seconds):
    minutes = seconds / 60
    hours, days = minutes / 60, minutes / 1440
    years = days / 365.25
    if years >= 100:
        return "> 100 years"
    if days >= 365.25:
        return f"{fixed(years)} years"
    if hours >= 48:
        return f"{fixed(days)} days"
    if minutes >= 60:
        return f"{fixed(hours)} h"
    if minutes >= 1:
        return f"{fixed(minutes)} min"
    return f"{fixed(seconds)} s"


def effort(s, proven, bound, shortest):
    """time and memory: of the proof, or estimated (~) for reaching the shortest known."""
    if not s.get("expanded"):
        return None, None
    if proven:
        return duration(s["s"]), memory(s["bytes"])
    growth = s.get("growth", 0)
    if growth <= 1 or shortest <= bound or not s["s"] or not s["bytes"]:
        return None, None
    ratio = math.exp(min(700, (shortest - bound) * math.log(growth)))
    return "~" + duration(s["s"] * ratio), "~" + memory(s["bytes"] * ratio)


def row(level, hall):
    n = level["number"]
    s = solution(level)
    moves, stars = s.get("moves", 0), int(hall[n]["stars"])
    record, bound = int(hall[n]["best_moves"]), s.get("at least", 0)
    kinds = [o["critter"] for o in level["objects"] if o["kind"] == "critter"]
    if not moves:
        status = NONE
    elif s["stars"] < stars:
        status = PARTIAL
    elif moves < record:
        status = BETTER
    elif bound >= moves:
        status = PROVEN
    else:
        status = EQUAL if moves == record else LONGER
    if status == BETTER and bound >= moves:
        status = PROVEN + ", " + BETTER
    complete = status not in (NONE, PARTIAL)
    proven = complete and bound >= moves
    bundled = moves if complete else None
    shortest = min(m for m in (record, bundled) if m)
    time, mem = effort(s, proven, bound, shortest)
    return {"number": n, "chapter": hall[n]["chapter"], "room": hall[n]["room"],
            "best": record, "bundled": bundled, "width": level["width"],
            "height": level["height"],
            "items": sum(o["kind"] == "item" and o["weight"] not in ("none", "static")
                         for o in level["objects"]),
            "stars": stars, "critters": len(kinds),
            **{name: kinds.count(kind) for kind, name in SPECIES.items()},
            "status": status, "proven": "yes" if proven else "no", "bound": bound or None,
            "bound %": round(100 * bound / shortest, 1) if bound else None,
            "method": s.get("method"),
            "expanded": int(s["expanded"]) if "expanded" in s else None,
            "stored": int(s["stored"]) if "stored" in s else None,
            "time": time, "memory": mem,
            "recorded": s.get("recorded")}


def workbook(rows):
    from openpyxl import Workbook
    from openpyxl.styles import Alignment, Font, PatternFill
    from openpyxl.utils import get_column_letter

    book = Workbook()
    sheet = book.active
    sheet.title = "Results"
    sheet.append([TITLES.get(c, c) for c in COLUMNS])
    at = {c: i for i, c in enumerate(COLUMNS)}
    for r in rows:
        values = [r[c] for c in COLUMNS]
        # Zero critters of a kind stays blank, so a filter offers (Blanks), 1, 2, ...
        for name in SPECIES.values():
            values[at[name]] = r[name] or None
        values[at["bound %"]] = r["bound %"] / 100 if r["bound %"] is not None else None
        values[at["recorded"]] = date.fromisoformat(r["recorded"]) if r["recorded"] else None
        sheet.append(values)
    narrow = {"critters", *SPECIES.values()}
    # Top left, so the filter button in the bottom right corner covers no text.
    for c, cell in zip(COLUMNS, sheet[1]):
        cell.font = Font(name="Arial", size=10, bold=True)
        cell.fill = PatternFill("solid", fgColor="D9E1F2")
        cell.alignment = Alignment(horizontal="left", vertical="top", wrap_text=True,
                                   text_rotation=90 if c in narrow else 0)
    green = PatternFill("solid", fgColor="C6EFCE")
    pale = PatternFill("solid", fgColor="EBF7EE")
    for r, line in zip(rows, sheet.iter_rows(min_row=2)):
        for cell in line:
            cell.font = Font(name="Arial", size=10)
        color = COLORS[next(k for k in (BETTER, PROVEN, EQUAL, LONGER, PARTIAL, NONE)
                            if k in r["status"])]
        status = line[at["status"]]
        status.fill = PatternFill("solid", fgColor=color[1:])
        if color in (COLORS[PROVEN], COLORS[BETTER]):
            status.font = Font(name="Arial", size=10, color="FFFFFF")
        # As in the first game's table: green where a solution holds the record.
        if r["bundled"] and r["proven"] == "yes":
            line[at["bundled"]].fill = green
        elif r["bundled"] and r["bundled"] <= r["best"]:
            line[at["bundled"]].fill = pale
        line[at["bound %"]].number_format = "0.0%"
        for c in ("best", "bundled", "bound", "expanded", "stored"):
            line[at[c]].number_format = "#,##0"
        line[at["recorded"]].number_format = "yyyy-mm-dd"
        for c in ("time", "memory"):
            line[at[c]].alignment = Alignment(horizontal="right")
            if r["proven"] == "yes" and r[c]:
                line[at[c]].fill = green
        for c in narrow | {"proven"}:
            line[at[c]].alignment = Alignment(horizontal="center")
    widths = {"number": 6, "chapter": 16, "room": 28, "best": 8, "bundled": 8, "width": 7, "height": 7, "items": 7, "stars": 6, "proven": 8, "bound": 8,
              "bound %": 8, "method": 8, "expanded": 13, "stored": 13, "time": 11, "memory": 10,
              "status": 22, "recorded": 12}
    for i, c in enumerate(COLUMNS, 1):
        sheet.column_dimensions[get_column_letter(i)].width = 3.6 if c in narrow else widths[c]
    sheet.row_dimensions[1].height = 84
    sheet.freeze_panes = "D2"
    sheet.auto_filter.ref = sheet.dimensions

    notes = book.create_sheet("Notes")
    for line in [
        ("Written by", "ff2/tools/render_results.py; do not edit by hand"),
        ("best", "Best result with all stars in the hall of fame: Fish Fillets 2 Reborn, read "
                 "2026-12-21 (docs/ff2-best-results.csv, docs/005)"),
        ("bundled", "The best solution with all stars we have (ff2/solutions), replayed by a port "
                    "of the game's rules. Green: proven shortest. Pale green: as short as the "
                    "record, not proven"),
        ("width, height", "Size of the room in cells"),
        ("critters", "Critters in the room; the next seven columns count them by kind. A kind that "
                     "is missing is blank, so filter a column for 1 and more (or not Blanks) to get "
                     "the rooms with that kind, in any combination with other columns"),
        ("items", "Movable items, without stars"),
        ("stars", "Stars in the room; every solution in this table collects all of them"),
        ("proven", "yes: no solution with all stars is shorter than bundled, shown by an "
                   "exhaustive exact search"),
        ("bound", "No solution with all stars has fewer moves"),
        ("bound %", "The bound as a share of the shortest solution known (best or bundled); "
                    "100 % means proven"),
        ("method", "The exact search behind the bound: A*, or layers for the search by layers, which "
                   "stores the same states in fewer bytes (docs/008)"),
        ("expanded, stored", "States the exact search behind the bound expanded and stored"),
        ("time, memory", "What that search took where it proved bundled (green). Marked ~: an "
                         "estimate of what an exact search would need to reach the shortest "
                         "solution known, carried from the bound at the growth per move the search "
                         "measured; orders of magnitude only. Blank: the search was too short to "
                         "measure its growth"),
        ("recorded", "The day bundled was first proven shortest; where it is not proven, the day the "
                     "present bound was reached. The days before 2026-12-24 were put together from "
                     "logs (docs/018)"),
    ]:
        notes.append(line)
    for line in notes.iter_rows():
        for cell in line:
            cell.font = Font(name="Arial", size=10, bold=cell.column == 1)
            cell.alignment = Alignment(vertical="top", wrap_text=True)
    notes.column_dimensions["A"].width = 18
    notes.column_dimensions["B"].width = 100
    book.save(os.path.join(DOCS, "ff2-results.xlsx"))

# Chapters by the colour of their symbol on the game's map, in rows from the bottom as on that map:
# the Fischwagen bottom left, the Übercritter top right. A pair is stacked, the first at the bottom.
CHAPTER_COLORS = {
    "Tutorial": "#d17312", "SunkenCity": "#8a6414", "CoralReef": "#ef064a", "ScrapYard": "#d23e28",
    "TropicalIslands": "#61b552", "PolarCircle": "#817dc8", "CTreasure": "#e59625", "UFO": "#6d3ca8",
    "VR": "#2f6f8f", "DeepCave": "#4f7a4b", "Lab": "#76776f", "CUbercritter": "#d94fdb"}
CHAPTER_ROWS = [
    ["Tutorial", "SunkenCity", "CoralReef"],
    ["ScrapYard", "PolarCircle", "TropicalIslands", "CTreasure"],
    ["VR", "UFO", "DeepCave", ("Lab", "CUbercritter")],
]
PROVEN_EDGE, OPEN_BAR = "#1b6e2a", "#8a4b00"


def mix(color, share):
    """The colour mixed with white: share 1 is the colour itself."""
    rgb = [int(color[i:i + 2], 16) for i in (1, 3, 5)]
    return "#" + "".join(f"{round(c * share + 255 * (1 - share)):02x}" for c in rgb)


def picture(chapters, rows):
    """Each chapter is a tree of rooms growing upwards from its name, one column per chain; a
    branch starts beside its parent, one step up."""
    box_w, box_h, gap_x, gap_y, pad, label, margin = 136, 52, 14, 18, 12, 48, 24
    by_number = {r["number"]: r for r in rows}
    title = {c["name"]: by_number[c["rooms"][0]["number"]]["chapter"] for c in chapters}
    blocks = {}
    for c in chapters:
        locks = ", ".join(str(r["number"]) for d in chapters for r in d["rooms"]
                          if c["name"] in r["unlocks"])
        opens = f"opens after {locks}" if locks else "the start"
        place, columns, links = {}, [], []
        for r in c["rooms"]:
            if r["after"] is None:
                col, level = len(columns), 0
                columns.append(0)
            else:
                pc, pl = place[r["after"]]
                level = pl + 1
                if columns[pc] == level:
                    col = pc
                else:
                    # A branch takes the first column to the right that is free from there up.
                    col = next((i for i in range(pc + 1, len(columns)) if columns[i] <= pl),
                               len(columns))
                    if col == len(columns):
                        columns.append(0)
                links.append((place[r["after"]], (col, level)))
            columns[col] = level + 1
            place[r["name"]] = (col, level)
        # Wide enough for the label too (estimated text widths).
        w = max(len(columns) * (box_w + gap_x) - gap_x, round(9 * len(title[c["name"]])),
                round(6.4 * len(opens))) + 2 * pad
        h = max(columns) * (box_h + gap_y) - gap_y + 2 * pad + label
        blocks[c["name"]] = {"chapter": c, "place": place, "links": links, "w": w, "h": h,
                             "opens": opens}

    def size(slot):
        if isinstance(slot, tuple):
            return max(blocks[s]["w"] for s in slot), sum(blocks[s]["h"] for s in slot) + gap_y
        return blocks[slot]["w"], blocks[slot]["h"]

    width = max(sum(size(s)[0] for s in row) + (len(row) - 1) * 2 * gap_x for row in CHAPTER_ROWS)
    width += 2 * margin
    heights = [max(size(s)[1] for s in row) for row in CHAPTER_ROWS]
    top = 64
    y = top + sum(heights) + (len(heights) - 1) * gap_y
    for row, row_h in zip(CHAPTER_ROWS, heights):
        bottom = y
        # Spread the chapters over the whole width.
        spare = width - 2 * margin - sum(size(s)[0] for s in row)
        step = spare / (len(row) - 1) if len(row) > 1 else 0
        x = margin
        for slot in row:
            slot_w, _ = size(slot)
            at = bottom
            for name in (slot if isinstance(slot, tuple) else (slot,)):
                b = blocks[name]
                b["x"], b["y"] = x + slot_w - b["w"], at - b["h"]
                at -= b["h"] + gap_y
            x += slot_w + step
        y = bottom - row_h - gap_y
    height = top + sum(heights) + (len(heights) - 1) * gap_y + 76

    out = []
    for name, b in blocks.items():
        c, color = b["chapter"], CHAPTER_COLORS[name]
        bx, by = b["x"], b["y"]
        out.append(f'<rect x="{bx}" y="{by}" width="{b["w"]}" height="{b["h"]}" rx="10" '
                   f'fill="{mix(color, 0.13)}" stroke="{mix(color, 0.45)}"/>')
        out.append(f'<text x="{bx + pad}" y="{by + b["h"] - 27}" font-size="15" font-weight="700" '
                   f'fill="{color}">{escape(title[name])}</text>'
                   f'<text x="{bx + pad}" y="{by + b["h"] - 11}" font-size="11.5" fill="#445">'
                   f'{b["opens"]}</text>')

        def at(p, b=b):
            return (b["x"] + pad + p[0] * (box_w + gap_x),
                    b["y"] + b["h"] - pad - label - box_h - p[1] * (box_h + gap_y))
        for a, z in b["links"]:
            (ax, ay), (zx, zy) = at(a), at(z)
            mid = zy + box_h + gap_y / 2
            out.append(f'<path d="M{ax + box_w / 2} {ay} V{mid} H{zx + box_w / 2} V{zy + box_h}" '
                       'fill="none" stroke="#7a8894" stroke-width="1.6"/>')
        fill = mix(color, 0.33)
        for r in c["rooms"]:
            x, top_y = at(b["place"][r["name"]])
            data = by_number[r["number"]]
            status = data["status"]
            strip = COLORS[BETTER if BETTER in status else status]
            proven = data["proven"] == "yes"
            moves = f'{data["bundled"]:,}' if data["bundled"] else "-"
            stars = " " + "★" * data["stars"] if data["stars"] else ""
            name_text = f'{r["number"]} {data["room"]}'
            if len(name_text) > 21:
                name_text = name_text[:20] + "…"
            shortest = min(m for m in (data["best"], data["bundled"]) if m)
            share = min(1.0, data["bound"] / shortest) if data["bound"] else 0
            out.append(f'<g><title>{r["number"]} {escape(data["room"])}: {moves} moves, record '
                       f'{data["best"]}, {escape(status)}'
                       + (f', at least {data["bound"]}' if data["bound"] else "") + '</title>'
                       f'<rect x="{x}" y="{top_y}" width="{box_w}" height="{box_h}" rx="6" fill="{fill}" '
                       f'stroke="{PROVEN_EDGE if proven else "#6b6b6b"}" '
                       f'stroke-width="{2.6 if proven else 1}"/>'
                       f'<rect x="{x + 1}" y="{top_y + 1}" width="6" height="{box_h - 2}" rx="3" '
                       f'fill="{strip}"/>'
                       f'<text x="{x + 12}" y="{top_y + 16}" font-size="11" font-weight="700">'
                       f'{escape(name_text)}</text>'
                       f'<text x="{x + 12}" y="{top_y + 32}" font-size="11.5" fill="#333">{moves} / '
                       f'{data["best"]:,}<tspan fill="#b8860b">{stars}</tspan></text>'
                       f'<rect x="{x + 12}" y="{top_y + 39}" width="{box_w - 22}" height="6" rx="3" '
                       f'fill="#fff" opacity="0.8"/>')
            if share:
                out.append(f'<rect x="{x + 12}" y="{top_y + 39}" width="{(box_w - 22) * share:.1f}" '
                           f'height="6" rx="3" fill="{PROVEN_EDGE if proven else OPEN_BAR}"/>')
            out.append('</g>')

    legend, x, ly = [], margin, height - 46
    for status, color in COLORS.items():
        if any((BETTER if BETTER in r["status"] else r["status"]) == status for r in rows):
            legend.append(f'<rect x="{x}" y="{ly}" width="8" height="16" rx="3" fill="{color}"/>'
                          f'<text x="{x + 14}" y="{ly + 13}" font-size="12.5">{status}</text>')
            x += 34 + round(6.6 * len(status))
    legend.append(f'<text x="{margin}" y="{ly + 36}" font-size="12.5" fill="#333">In each room: '
                  'number and name, our moves / the record, stars; a thick green frame: proven shortest. '
                  'Bar: the proven lower bound as a share '
                  'of the shortest solution known. A line leads to the room that opens next; the rooms '
                  'of a chapter rise from its name, as on the game\'s map.</text>')
    proven = sum(r["proven"] == "yes" for r in rows)
    head = (f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
            f'viewBox="0 0 {width} {height}" font-family="Segoe UI, Arial, sans-serif" fill="#17202a">'
            '<!-- Generated by ff2/tools/render_results.py; do not edit. -->'
            f'<rect width="{width}" height="{height}" fill="#fbfaf7"/>'
            f'<text x="{margin}" y="32" font-size="22" font-weight="600">Fish Fillets 2: the campaign and '
            'its shortest known solutions</text>'
            f'<text x="{margin}" y="52" font-size="13" fill="#444">{len(rows)} rooms, {proven} with a '
            'proven shortest solution. Chapters coloured as their symbols on the game\'s map.</text>')
    with open(os.path.join(DOCS, "ff2-level-map.svg"), "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join([head, *out, *legend, "</svg>\n"]))

def main():
    with open(os.path.join(DOCS, "ff2-best-results.csv"), encoding="utf-8-sig") as fh:
        hall = {int(r["level"]): r for r in csv.DictReader(fh)}
    levels = []
    for path in glob.glob(os.path.join(ROOT, "levels", "*.json")):
        if os.path.basename(path) != "map.json":
            with open(path, encoding="utf-8") as fh:
                levels.append(json.load(fh))
    levels = sorted((l for l in levels if l["number"]), key=lambda l: l["number"])
    if not levels:
        raise SystemExit("no rooms; run ff2/tools/extract_levels.py first")
    rows = [row(l, hall) for l in levels]
    with open(os.path.join(DOCS, "ff2-results.csv"), "w", encoding="utf-8", newline="") as fh:
        out = csv.writer(fh, lineterminator="\n")
        out.writerow([TITLES.get(c, c) for c in COLUMNS])
        out.writerows([r[c] for c in COLUMNS] for r in rows)
    workbook(rows)
    with open(os.path.join(ROOT, "levels", "map.json"), encoding="utf-8") as fh:
        picture(json.load(fh)["chapters"], rows)
    count = {}
    for r in rows:
        count[r["status"]] = count.get(r["status"], 0) + 1
    done = [r for r in rows if r["bundled"]]
    print(count)
    print(f"{len(done)} rooms with all stars: {sum(r['bundled'] for r in done)} moves, "
          f"records of the same rooms {sum(r['best'] for r in done)}")


if __name__ == "__main__":
    main()
