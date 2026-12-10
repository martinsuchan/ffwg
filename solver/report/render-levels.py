"""Render level pictures for the solver report (solver/report/img/*.webp).

Each picture is the level's opening position after the first settle, drawn with the
game's own art: the room background plus every model's picture at its cell, as the
live view does (the level's entry in solver/levels/images.json, PNGs from legacy/). The settled
positions come from `ffsolve trace <level> --moves ""`, so a model the level file
declares in mid-water is drawn where it comes to rest.

    python solver/report/render-levels.py start corals barrel ...
    python solver/report/render-levels.py            # the report's default set

Needs Pillow and a built ffsolve (scripts\\build-solver.ps1).
"""
import json
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
LEVELS = ROOT / "solver" / "levels"
LEGACY = ROOT / "legacy"
OUT = Path(__file__).resolve().parent / "img"
FFSOLVE = ROOT / "solver" / "src" / "FishFillets.Cli" / "bin" / "Release" / "net11.0" / "ffsolve.dll"

DEFAULT = ["start", "wc", "society", "gems", "duckie", "cabin1",
           "barrel", "map", "hole", "propulsion", "corals", "hanoi", "experiments"]


def settled(level: str):
    out = subprocess.run(["dotnet", str(FFSOLVE), "trace", level, "--moves", ""],
                         capture_output=True, text=True, check=True).stdout.splitlines()
    return json.loads(out[1])["s"]   # [x, y, left, alive, out, lost, deathRounds] per model


def render(level: str):
    lv = json.loads((LEVELS / f"{level}.json").read_text(encoding="utf-8"))
    pictures = json.loads((LEVELS / "images.json").read_text(encoding="utf-8"))
    pics = pictures["levels"][level]
    cell = pictures["cell"]
    state = settled(level)
    canvas = Image.new("RGBA", (lv["width"] * cell, lv["height"] * cell), (8, 30, 48, 255))
    bg = LEGACY / pics["background"]
    if bg.exists():
        canvas.alpha_composite(Image.open(bg).convert("RGBA"))
    draw = ImageDraw.Draw(canvas)
    for model, pic, s in zip(lv["models"], pics["models"], state):
        x, y, left, alive, out, lost = s[:6]
        if out or lost:
            continue
        if "fish" in pic:
            key = ("left" if left else "right") if alive else ("deadLeft" if left else "deadRight")
            path = pic.get(key) or pic.get("image")
        else:
            path = pic.get("image")
        px, py = x * cell, y * cell
        if path and (LEGACY / path).exists():
            canvas.alpha_composite(Image.open(LEGACY / path).convert("RGBA"), (px, py))
        else:  # no picture: draw the shape as squares
            for r, row in enumerate(model["shape"].split("\n")):
                for c, ch in enumerate(row):
                    if ch == "X":
                        draw.rectangle([px + c * cell, py + r * cell,
                                        px + (c + 1) * cell - 1, py + (r + 1) * cell - 1],
                                       fill=(200, 160, 90, 255))
    OUT.mkdir(exist_ok=True)
    target = OUT / f"{level}.webp"
    canvas.convert("RGB").save(target, "WEBP", quality=80, method=6)
    print(f"{level}: {canvas.width}x{canvas.height} -> {target.relative_to(ROOT)} "
          f"({target.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    for name in sys.argv[1:] or DEFAULT:
        render(name)
