# E2e regression suite

Browser-driven regression tests for the web port, using [Playwright](https://playwright.dev/)
(the library, with a tiny custom runner - not `@playwright/test`). They drive
the **dev server** the same way a session would verify a change by hand, so they
double as living examples of how to inspect the running game.

## Running

From the repo root (Windows 11) - starts the dev server if needed, runs, stops it:

```
scripts\test.ps1                 # all cases
scripts\test.ps1 -Filter pedometer   # only cases whose filename matches
scripts\test.ps1 -KeepServer     # leave the dev server running afterwards
```

Or, with a dev server already running (`scripts\start.ps1`), from `web/`:

```
npm run test:e2e                 # = node tests/run.mjs
FFWG_TEST=06 npm run test:e2e    # filter by filename substring (bash)
```

Prerequisites: assets must be built once (`scripts\setup.ps1`), and Playwright's
Chromium (`npx playwright install chromium`, which `scripts\test.ps1` runs for
you). Env vars: `FFWG_BASE_URL` (default `http://localhost:5173/`), `FFWG_TEST`
(filename filter).

## How it works

- `run.mjs` - discovers `cases/NN-*.mjs`, runs each against a fresh browser
  context, prints PASS/FAIL, exits non-zero on any failure.
- `lib.mjs` - shared helpers (`gotoWorldmap`, `canvasMapper`, `nodeXY`, ...).
- Each case default-exports `async ({ page, baseURL }) => { ... }`; it throws
  (or returns `{ pass: false }`) to fail, and may return `{ detail }` for the
  summary line.

Tests read live game state through **`window.__game`** - a dev-only handle set
in `main.ts` (gated on `import.meta.env.DEV`, so it never ships in production).
`window.__game.scene.keys.<key>` reaches each scene's internals.

## Cases

| File | Covers |
|------|--------|
| `01-worldmap` | boot, 4 mask-driven corner buttons + hover reveal, dot-sized node hover (docs/027/038/039) |
| `02-pedometer` | solved-node pedometer: masked buttons, numbers.png digits, localized solver text, clean map, Cancel (docs/039/040) |
| `03-level-and-back` | loading a level from the map, and browser Back returning to it (docs/027/040) |
| `04-settings` | dialog/voice language setting wiring + persistence, UI strings and map names localized (cs/en/nl; en voiced from cs), the Options language row (cs + en) rebuilding itself in the new language (docs/038, 090) |
| `05-levels-load` | **all** map levels load their Lua + survive live ticks, headless; plus a host-binding sweep: every function legacy `registerFunc()`s for the level context (`LevelScript.cpp`, `Planner.cpp`, `Scripter.cpp`; 58, minus an allowlist of 8 undo/status fns) is bound in each live engine (docs/024/028/033/035/082) |
| `06-solutions-validate` | **all** `legacy/solution/*.lua` replay to solved through the ported engine; a solution with no `legacy/script/<level>/` would be skipped as "no-level" (none today) (docs/022/023/024/035/082/083) |
| `07-sandbox-mode` | `/` gates progression (only the root node open), `/sandbox` unlocks every node (docs/045) |
| `08-progress-backup` | progress backup round-trip + hardened restore: solutions re-validated, malformed/oversized files refused (docs/072) |
| `09-replay-export` | replay -> MP4: 16:9 layout for every room, capped `cannons` exports parsed back (codec, size, duration, audio track), scene restored after export, browser Back mid-export, WASM AAC fallback when native AAC is blocked (docs/078/080) |
| `10-plan-interrupt` | start-of-level greet (first round drives nothing, queued key moves on round 2); a death and a model fully out each interrupt the plan once and unbusy all models; `LevelScript.interruptPlan()` empties a real Lua plan FIFO (docs/082) |
| `11-zx-effect` | emulator's room runs the `zx` draw effect: one model on the effect canvas, exact ZX corner colours (lossless emulator atlas), steps once per cycle (docs/084) |
| `12-mirror-effect` | submarine's mirror: capture + shader right after the mirror (last model) and before the UI, body sprite hidden, camera framebuffer on; a real glass pixel equals its mirrored source left of the mirror (docs/084) |
| `13-solution-compare` | sandbox compare (key C): the state diff on synthetic input, every `legacy/solution/old` original lined up with its replacement (segments tile both, diffs start/end in shared states, twin items as a set), and the scene: level music, arrow steps, playing redhat's difference with the shorter side waiting (docs/086) |
| `14-replay-bands-and-back` | the replay's hint line and media buttons in bands above/below the room (narrowest room noground + barrel; step counter stays in the room), and browser Back from replay and compare to the level, then to the map, with one Back after Esc (docs/087) |
| `15-windoze-replay` | windoze's replay plays the big fish's unrecorded blocked push before move 163, so the live script hands control to the extra couple (unbusy while they move, normal fish busy until both are out); every fish is drawn facing its side, also in a held busy pose (docs/035, 088) |

`05`, `09`, `06`, `14` and `13` are the slowest (~15 s / ~13 s / ~12 s / ~10 s / ~10 s, headless Chromium against the dev server); the whole suite takes about 1.5 minutes.

## Production build (separate)

`production-build.mjs` is **not** part of the default suite - it smoke-tests a
built `publish/` package (no `window.__game`; Lua loads from `<site>/legacy/`),
proving the docs/041 production `LEGACY_ROOT` path. Run it after `scripts\publish.ps1`:

```
npx http-server .\publish -p 8123 -c-1 --silent    # serve the package
node web\tests\production-build.mjs                 # FFWG_PROD_URL to override
```

## Adding a case

Drop a `cases/NN-name.mjs` exporting `name` + a default async function. Prefer
asserting on `window.__game` scene state over pixels; keep it deterministic
(seed `localStorage` via `page.addInitScript` before `gotoWorldmap`). The many
one-off probes under a session's scratchpad are the raw material - promote the
durable ones here.
