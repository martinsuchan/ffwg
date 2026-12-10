// Exports every world-map level's physics-relevant geometry to JSON for the
// C# solver (solver/, see solver/docs/001).
//
// Why a browser script: web/src/lua/levelLoader.ts is the only thing that
// knows how to turn legacy/script/<level>/{models,code}.lua into a model list
// (wasmoon + the Lua 5.0 compat shim + the file_include pre-scan + the
// final-level goal reassignment - docs/005/008/024), and it's written against
// browser globals (fetch, window.location.origin, import.meta.env). Rather
// than fork it for Node, this drives the real dev server through Playwright -
// exactly the pattern web/tests/cases/05 already uses to sweep all 80 levels.
//
// Output: one solver/levels/<codename>.json per level, holding ONLY what the
// physics needs - room size plus each model's kind/position/shape/goal/facing.
// Animation frames, pictures and waves are deliberately dropped (the solver has
// no rendering, dialogs or scripting - see solver/docs/001).
//
// Plus one solver/levels/images.json for the solver's live view (ffedit
// --watch, solver/docs/033): per level, the pictures to draw instead of
// coloured squares, as paths relative to legacy/ (the "images/..." form the
// Lua uses), so the viewer needs no game logic. Each level's models[] is
// index-aligned with its level file's models[]:
//   { "cell": 15,
//     "levels": {
//       "barrel": {
//         "background": "images/barrel/barely-poz.png",
//         "models": [
//           { "image": "images/barrel/barely-okoli.png" },          // wall, items
//           { "image": null },                                     // no picture
//           { "image": "...", "fish": "small",                     // fish
//             "left": "images/fishes/small/left/body_rest_00.png", "right": "...",
//             "deadLeft": "images/fishes/small/left/body_skeleton_00.png",
//             "deadRight": "..." } ] }, ... } }
// "image" is the still the room opens with (the anim/phase/facing the level's
// init leaves the model in - what the web's replay and compare views draw, see
// resolveInitialFrame), drawn unscaled with its top-left at (x*cell, y*cell)
// like every sprite in the port. It is null when the model has no picture or
// is invisible at init; the viewer draws a square for it. A fish swaps to the
// rest or skeleton frame of its current facing. Only the viewer (and
// solver/report/render-levels.py) reads it: the solver's LevelLoader never
// opens it. One model per line keeps the checked-in file diff-friendly.
//
// Usage (from web/):  node tools/export-levels.mjs      (needs the dev server)
// Or via PowerShell:  scripts\export-levels.ps1         (starts/stops it for you)
//
// Env:
//   FFWG_BASE_URL   dev-server URL (default http://localhost:5173/)
//   FFWG_OUT_DIR    output directory (default <repo>/solver/levels)

import { chromium } from "playwright";
import { existsSync, mkdirSync, writeFileSync } from "fs";
import { fileURLToPath } from "url";
import { dirname, join, resolve } from "path";

import { gotoWorldmap, nodeCodenames } from "../tests/lib.mjs";

const BASE_URL = process.env.FFWG_BASE_URL ?? "http://localhost:5173/";
const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..", "..");
const OUT_DIR = process.env.FFWG_OUT_DIR ?? join(repoRoot, "solver", "levels");

/**
 * images.json: the levels in export order, one model per line (a level's
 * pictures change model by model, so that is the unit a diff should show).
 */
function formatImages(cell, levels) {
  const entries = Object.entries(levels).map(([cn, l]) => {
    const models = l.models.map((m) => `    ${JSON.stringify(m)}`).join(",\n");
    return (
      `  ${JSON.stringify(cn)}: {\n` +
      `   "background": ${JSON.stringify(l.background)},\n` +
      `   "models": [\n${models}\n   ]\n` +
      `  }`
    );
  });
  return `{\n "cell": ${cell},\n "levels": {\n${entries.join(",\n")}\n }\n}\n`;
}

/**
 * Nulls every picture path that isn't a file under legacy/ (the viewer then
 * draws that model as a square) and counts the models left with a picture.
 */
function checkImages(cn, images) {
  const missing = new Set();
  const keep = (p) => {
    if (p === null || existsSync(join(repoRoot, "legacy", p))) return p;
    missing.add(p);
    return null;
  };
  images.background = keep(images.background);
  let drawn = 0;
  for (const m of images.models) {
    for (const key of ["image", "left", "right", "deadLeft", "deadRight"]) {
      if (key in m) m[key] = keep(m[key]);
    }
    if (m.image !== null) drawn++;
  }
  for (const p of missing) console.log(`\x1b[33mWARN\x1b[0m  ${cn}: no legacy/${p}`);
  return { drawn };
}

const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width: 1100, height: 900 } });
const page = await context.newPage();

let failures = 0;
try {
  await gotoWorldmap(page, BASE_URL);
  const codenames = await nodeCodenames(page);
  // The ending level ("both fish at home", docs/050) is a real playable room
  // reachable only via branch_setEnding, so it isn't in the node list.
  const ending = await page.evaluate(
    () => window.__game.scene.keys.worldmap.mapData.ending?.codename ?? null,
  );
  const all = ending ? [...codenames, ending] : [...codenames];

  console.log(`Exporting ${all.length} level(s) from ${BASE_URL} -> ${OUT_DIR}\n`);
  mkdirSync(OUT_DIR, { recursive: true });

  const results = await page.evaluate(async (cns) => {
    const loader = await import("/src/lua/levelLoader.ts");
    const out = [];
    for (const cn of cns) {
      try {
        const level = await loader.loadLevelModels(cn);
        // A side's frames, falling back to the other side like the web's
        // resolveFrame (items only ever fill the left one).
        const frames = (m, anim, left) => {
          const f = m.anims[anim];
          if (!f) return [];
          const side = left ? f.left : f.right;
          return side.length > 0 ? side : left ? f.right : f.left;
        };
        const first = (m, anim, left) => frames(m, anim, left)[0] ?? null;
        // resolveInitialFrame: the init's anim + phase (truncated, < 0 -> 0).
        const still = (m) => {
          if (!m.initialAnim || m.initialEffect === "invisible") return null;
          const list = frames(m, m.initialAnim, m.isLeft);
          if (list.length === 0) return null;
          const rank = Math.trunc(m.initialPhase);
          return list[rank < 0 ? 0 : rank % list.length];
        };
        const images = {
          background: level.bgPicture || null,
          models: level.models.map((m) => {
            const fish = m.kind === "fish_small" ? "small" : m.kind === "fish_big" ? "big" : null;
            const entry = { image: still(m) };
            if (fish) {
              entry.fish = fish;
              entry.left = first(m, "rest", true);
              entry.right = first(m, "rest", false);
              entry.deadLeft = first(m, "skeleton", true);
              entry.deadRight = first(m, "skeleton", false);
            }
            return entry;
          }),
        };
        out.push({
          cn,
          ok: true,
          data: {
            name: cn,
            width: level.roomWidth,
            height: level.roomHeight,
            models: level.models.map((m) => ({
              kind: m.kind,
              x: m.x,
              y: m.y,
              shape: m.shape,
              goal: m.goal,
              isLeft: m.isLeft,
            })),
          },
          images,
          cell: loader.GRID_SCALE,
        });
      } catch (e) {
        out.push({ cn, ok: false, err: String((e && e.message) || e) });
      }
    }
    return out;
  }, all);

  const index = [];
  const images = {};
  let cell = null;
  for (const r of results) {
    if (!r.ok) {
      failures++;
      console.log(`\x1b[31mFAIL\x1b[0m  ${r.cn}: ${r.err}`);
      continue;
    }
    // Stable, diff-friendly output: the file is checked in, so churn matters.
    writeFileSync(join(OUT_DIR, `${r.cn}.json`), JSON.stringify(r.data, null, 1) + "\n");
    const pictures = checkImages(r.cn, r.images);
    images[r.cn] = r.images;
    if (cell !== null && r.cell !== cell) throw new Error(`${r.cn}: cell size ${r.cell}, other levels ${cell}`);
    cell = r.cell;
    const movable = r.data.models.filter((m) => m.kind !== "item_fixed").length;
    index.push(r.cn);
    console.log(
      `\x1b[32mOK\x1b[0m    ${r.cn.padEnd(14)} ${String(r.data.width).padStart(3)}x${String(r.data.height).padStart(2)}` +
        `  ${String(r.data.models.length).padStart(4)} models (${movable} movable)` +
        `  ${String(pictures.drawn).padStart(4)} pictures${r.images.background ? "" : ", no background"}`,
    );
  }
  writeFileSync(join(OUT_DIR, "index.json"), JSON.stringify(index, null, 1) + "\n");
  writeFileSync(join(OUT_DIR, "images.json"), formatImages(cell ?? 15, images));

  console.log(`\n${index.length}/${results.length} exported${failures ? ` - ${failures} FAILED` : ""}`);
} finally {
  await context.close();
  await browser.close();
}

process.exit(failures ? 1 : 0);
