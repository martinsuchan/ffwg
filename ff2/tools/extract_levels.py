"""Export every Fish Fillets 2 room and the campaign map from an installed copy of the game.

Usage:  python ff2/tools/extract_levels.py [<game folder> [<out folder>]]

Writes ff2/levels/<Name>.json (112 campaign rooms, 6 bonus rooms as Bonus_<Name>.json) and
ff2/levels/map.json (chapters, chains, locks, intros). The output is the game's content:
it is gitignored, do not publish it. Format and rules: ff2/docs/002-*.md.
"""
import csv, json, os, sys

from ff2data import DEFAULT_GAME, Game, blocks, fields, parse_blocks

HERE = os.path.dirname(os.path.abspath(__file__))
CRITTERS = {"ct_small_fish": "small_fish", "ct_big_fish": "big_fish", "ct_seahorse": "seahorse",
            "ct_sea_turtle": "sea_turtle", "ct_small_crab": "small_crab",
            "ct_big_crab": "big_crab", "ct_snail": "snail"}
# The hall of fame numbers the rooms like RoomTable.txt, except for these in chapter VR.
VR_ORDER = ["VRPrelude", "StoneHeart", "NotEnoughSpace", "ArnieAndArnie", "SnailAndSteel",
            "GetThePassword", "PipePuzzle", "InTheEngineRoom0", "TheBottleInTheBottle",
            "IceTrap", "SnailInthePyramid0"]


def pair(s):
    a, b = s.split(";")
    return a, b


def goal_cells(room, f, dx, dy):
    """Cells whose centre is in the selection named 'goal' (game: pixel test, even-odd)."""
    for sel in blocks(room, "CSelection"):
        if fields(sel).get("name") != "goal":
            continue
        pts = []
        for line, inner in sel:
            if inner is None and line.startswith("SPosF vertex "):
                x, y = pair(line[len("SPosF vertex "):])
                pts.append((int(float(x) * dx), int(float(y) * dy)))
        cells = []
        for y in range(int(f["ySize"])):
            for x in range(int(f["xSize"])):
                px, py = x * dx + dx // 2, y * dy + dy // 2
                inside, (ax, ay) = False, pts[-1]
                for bx, by in pts:
                    up, down = ay <= py < by, by <= py < ay
                    cross = (ax - px) * (by - py) - (ay - py) * (bx - px)
                    if (up and cross > 0) or (down and cross < 0):
                        inside = not inside
                    ax, ay = bx, by
                if inside:
                    cells.append([x, y])
        return cells
    raise ValueError("get_on_place room without a goal selection")


def convert(name, text):
    room = blocks(parse_blocks(text), "CRoom")[0]
    f = fields(room)
    gr = fields(blocks(room, "CRoomGrRepresentation")[0])
    goal = f.get("goal", "rgt_standard")[len("rgt_"):]
    level = {
        "name": name, "width": int(f["xSize"]), "height": int(f["ySize"]),
        "waterLevel": int(f["waterLevel"]) if "waterLevel" in f else None,
        "goal": goal, "maxMoves": int(f["maxMoves"]) if "maxMoves" in f else None,
        "objects": [],
    }
    if goal == "get_on_place":
        level["goalCells"] = goal_cells(room, f, int(gr["dX"]), int(gr["dY"]))
    for head, b in room:
        cls = head.split(" ")[0]
        if b is None or cls not in ("CRoomObject", "CCritter"):
            continue
        o = fields(b)
        if o["placed"] != "true" or o.get("dead", "false") != "false":
            raise ValueError(f"{name}: object not placed or dead")
        shape = fields(blocks(b, "CShape")[0])
        w, h, cells = int(shape["xSize"]), int(shape["ySize"]), shape["fields"]
        if len(cells) != w * h or set(cells) - {"0", "1"}:
            raise ValueError(f"{name}: bad shape")
        x, y = pair(o["pos"])
        item = {"id": len(level["objects"]), "name": o["name"], "kind": o["type"][len("rot_"):],
                "weight": o["weight"][len("ow_"):], "x": int(x), "y": int(y)}
        if cls == "CCritter":
            item["critter"] = CRITTERS[o["critType"]]
            item["look"] = o["lookDir"][len("dir_"):]
            if item["critter"] == "snail":
                item["stick"] = o["stickDir"][len("dir_"):]
        if o.get("dangerous") == "true":
            item["dangerous"] = True
        if o.get("goal") == "true":
            item["goal"] = True
        beams = []
        for e in blocks(b, "SBeamEmitor"):
            e = fields(e)
            bx, by = pair(e["pos"])
            beams.append({"x": int(bx), "y": int(by), "dir": e["dir"][len("dir_"):]})
        if beams:
            item["beams"] = beams
        item["shape"] = "\n".join(
            "".join(".X"[cells[r * w + c] == "1"] for c in range(w)) for r in range(h))
        level["objects"].append(item)
    return level


def parse_map(text):
    """_room_map.txt -> chapters; a ROOM opens when the one before it in its chain is solved,
    and a BRANCH starts a new chain at the last room before it."""
    tokens = [l.strip() for l in text.split("\n")]
    chapters, stack, last, room, chapter = [], [], None, None, None
    pending = None
    for t in tokens[1:]:
        word, _, rest = t.partition(" ")
        if word == "{":
            stack.append((pending, last))
            pending = None
        elif word == "}":
            kind, before = stack.pop()
            if kind == "BRANCH":
                last = before
        elif word == "CLUSTER":
            chapter = {"name": rest, "locks": [], "rooms": []}
            chapters.append(chapter)
            last, pending = None, word
        elif word == "BRANCH":
            pending = word
        elif word == "ROOM":
            room = {"name": rest, "after": last, "unlocks": [], "intros": []}
            chapter["rooms"].append(room)
            last, pending = rest, word
        elif word == "KEY":
            room["unlocks"].append(rest)
        elif word == "INTRO":
            room["intros"].append(rest)
        elif word == "CAMPAIGN":
            pending = word
    for c in chapters:
        c["locks"] = [r["name"] for d in chapters for r in d["rooms"] if c["name"] in r["unlocks"]]
    return chapters


def main():
    game = Game(sys.argv[1] if len(sys.argv) > 1 else DEFAULT_GAME)
    out = sys.argv[2] if len(sys.argv) > 2 else os.path.join(HERE, "..", "levels")
    os.makedirs(out, exist_ok=True)
    rooms = {k.split("/")[-1][:-4]: v.decode("cp1250").replace("\r", "")
             for k, v in game.package("Rooms/Rooms.f2p").items()}
    bonus = {k.split("/")[-1][:-4]: v.decode("cp1250").replace("\r", "")
             for k, v in game.package("Bonuses/Bonuses.f2p").items() if "/Rooms/" in "/" + k and k.endswith(".txt")}
    texts = game.package("Texts/Texts.f2p")
    table = next(v for k, v in texts.items() if k.endswith("RoomTable.txt")).decode("cp1250")
    rows = [l.split(" ", 2) for l in table.replace("\r", "").split("\n") if l.count(" ") >= 2]

    order = [(n, t) for k, n, t in rows if k in "TRBF" and "/" not in n]
    czech = dict(order)
    names = [n for n, _ in order]
    at = names.index(VR_ORDER[0])
    assert sorted(names[at:at + len(VR_ORDER)]) == sorted(VR_ORDER)
    names[at:at + len(VR_ORDER)] = VR_ORDER
    with open(os.path.join(HERE, "..", "docs", "ff2-best-results.csv"), encoding="utf-8-sig") as fh:
        hall = {int(r["level"]): r for r in csv.DictReader(fh)}
    assert len(names) == len(hall) == 112

    chapters = parse_map(rooms["_room_map"])
    mapped = {r["name"]: c["name"] for c in chapters for r in c["rooms"]}
    assert sorted(mapped) == sorted(names), "campaign map and room table differ"

    levels = []
    for number, name in enumerate(names, 1):
        level = convert(name, rooms[name])
        stars = sum(o["weight"] == "none" for o in level["objects"])
        assert stars == int(hall[number]["stars"]), f"{name}: star count differs from hall of fame"
        levels.append({"name": name, "number": number, "title": hall[number]["room"],
                       "titleCs": czech[name], "chapter": mapped[name], **level})
    for kind, path, title in rows:
        if "/" in path:
            name = path.split("/")[-1][:-4]
            level = convert("Bonus_" + name, bonus[name])
            levels.append({"name": level["name"], "number": None, "title": None,
                           "titleCs": title, "chapter": None, **level})

    for level in levels:
        with open(os.path.join(out, level["name"] + ".json"), "w", encoding="utf-8", newline="\n") as fh:
            json.dump(level, fh, ensure_ascii=False, indent=1)
    number = {n: i for i, n in enumerate(names, 1)}
    for c in chapters:
        for r in c["rooms"]:
            r["number"] = number[r["name"]]
    with open(os.path.join(out, "map.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump({"chapters": chapters}, fh, ensure_ascii=False, indent=1)
    print(f"{len(levels)} rooms and {len(chapters)} chapters written to {os.path.abspath(out)}")


if __name__ == "__main__":
    main()
