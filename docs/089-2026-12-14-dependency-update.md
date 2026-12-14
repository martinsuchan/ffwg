# 089 - Dependency update: Vite 8, TypeScript 7, Phaser 4.3

2026-12-14

Routine check that the web port and the solver build on the newest stable versions of
everything they depend on. Majors included where they built and tested clean.

## What was done

- **Web (`web/package.json`):**
  - `phaser` 4.2.0 → 4.3.0
  - `mediabunny` + `@mediabunny/aac-encoder` 1.64.0 → 1.66.7 (still pinned exact, 078)
  - `vite` 6.4 → **8.4.3** (major: Rolldown bundler, no esbuild)
  - `typescript` 5.9 → **7.0.2** (major: the native compiler)
  - `playwright` 1.61 → 1.66
  - `wasmoon` 1.16.0 was already the newest.
  - `vite.config.ts` and `tsconfig.json` needed no change: `tsc -b` is clean, and the
    build output keeps the same chunks (lazy `mediabunny-aac-encoder`, bundled `glue.wasm`).
- **Asset tools (`scripts/asset-tools`):** `sharp` 0.35.3 → 0.35.6, `maxrects-packer`
  2.7.3 → **3.0.0** (major). The atlases for all 86 `legacy/images` folders are
  byte-identical before and after (`menu` and `demo_briefcase` don't fit one page with
  either version, same as before).
- **Solver (C#):** `MSTest` 4.0.2 → 4.5.3. The .NET SDK 11.0.101 / runtime 11.0.1 were
  already the newest.
- **Solver (Rust):** nothing to do. The toolchain pin 1.100.1 is the newest stable, and
  every crate in `Cargo.lock` is at its newest stable release (`cargo update` changes
  nothing; `libc` 1.0 is still alpha).

- **Python (`transformer/`, `solver/report/render-levels.py`):** Python 3.13 (Microsoft
  Store, x64 under emulation) → **3.15.3** (python.org, native ARM64, per-user, first on
  PATH; 3.13 stays installed for other tools, `py -3.13`). NumPy 2.5.5, Pillow 13.0.0.
  `render-levels.py` renders a byte-identical `img/start.webp` with Pillow 13.
- **Audit:** `npm audit` (web + asset-tools) 0 vulnerabilities; `dotnet list package
  --vulnerable --include-transitive` none. Rust not audited (`cargo-audit` not installed).

Verified: `scripts\test.ps1` 15/15, `scripts\build.ps1`, `scripts\publish.ps1` +
`web/tests/production-build.mjs` PASS, `scripts\build-solver.ps1` 1665 passed / 1 skipped
(the usual `Fuzz_Deep`). Transformer on Python 3.15: unit suite OK, `fft distance --all`
all match, `fft verify --all` 52 of 81 levels OK before the run was stopped by hand (the
long tail, map/propulsion/grail, takes ~45 min more; nothing in `transformer/` changed),
6-20 % faster per level than 3.13 under x64 emulation.

## Open for next time

- The production build warns that wasmoon's Node-only imports (`module`, `url`) are
  externalized for the browser. Harmless (that code path never runs in a browser).
- Two `CS8604` nullable warnings in `solver/tests/.../Micro/MicroLevel.cs` (static
  initializer order) predate this update; the test project doesn't treat warnings as errors.
- The repo has no Python requirements file; NumPy (transformer) and Pillow (report) are
  installed by hand.
