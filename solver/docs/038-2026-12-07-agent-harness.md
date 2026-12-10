# 038 — `ffgame`: a text harness for AI agents to play the levels (2026-12-07)

This follows a survey of published "AI plays a game" projects: Claude/Gemini plays Pokémon,
BALROG, Factorio Learning Environment, BabaIsBench / Baba Is Eval, ARC-AGI-3, Sokoban
LLM benchmarks, Voyager, LLM-Modulo. The closest relatives of Fish Fillets are Baba Is
You and Sokoban: grid puzzles with irreversible moves where a single push can make a
level unsolvable. Their findings agree:

- the agent should get the game state as **text** (exact coordinates), not pixels;
- a **stateless CLI** is enough as the interface (BabaIsBench's `baba`), and any coding agent
  can drive it;
- **macro actions** ("swim there", "push that") matter more than raw controls, as Gemini's
  pathfinder did in Pokémon;
- LLMs are weak at exact long-horizon search, so **the LLM plans sub-goals and an exact
  searcher fills them in** (LLM-Modulo);
- make **undo, checkpoints and dry runs** easy, along with automatic warnings and notes;
- keep **tracks** so the results stay comparable, and score efficiency against the best
  known solution (ARC-AGI-3).

## What landed

New project `src/FishFillets.Harness` builds the exe `ffgame`. It runs on the existing
physics port, so every move is the real game's move.

- **Stateless:** each call loads `.ffgame/session.json`, replays the move list on
  `Room.ApplyMove`, runs one command, saves atomically, and appends to `log.jsonl`. The session
  folder comes from `--session`, then `FFGAME_SESSION`, then `./.ffgame`. Blocked moves are
  never recorded, so the stored moves are always a valid `saved_moves`.
- **Text view:** a labelled map (coordinate rulers on all sides; fish drawn `<>`/`{}`
  pointing the way they face; items labelled a–z for light, A–Z for heavy, with suffixes
  past 26 and a two-character mode for levels with 100+ items). It also prints an object
  list with weights, sizes and goals, and after each command a diff ("Changed: b
  (16,7) -> (17,7)"), events (a death, a fish leaving) and the status.
- **Tracks:**
  - `raw`: moves only;
  - `macro`: adds `goto`, `reach`, `push`, `exit`;
  - `full`: adds `search` and `solve`.

  A track is fixed when the session is created.
- **Macros are exact.** `Router` runs a BFS over the placements of one fish and accepts a step
  only if every other model's state-key bytes stay the same, so "without disturbing anything"
  is checked, not assumed. `push` is all or nothing, and checks the item's real displacement.
- **`search <conditions>`:** a breadth-first search over full states, with death pruning,
  `--freeze` and `--only`, for sub-goals such as `a.x=12 big.in` or `small.out`. It returns the
  shortest moves, or proves the goal impossible within the budget.
- **`solve`:** runs the real A* from the current position. It builds a level JSON from the
  current state (positions and facing; fish that are out, and lost items, are dropped), solves
  it, then **replays the answer on the real game** before showing it.
- **Safety net:** warnings for a dead fish, a stall, and a fish or must-leave item that can
  never reach the border (`StuckAnalysis`; `InternalsVisibleTo ffgame` on Search). `move`
  stops at the first blocked move and says why, and stops at a death or once solved.
  Repeat counts work (`R3u2`).
- **Bookkeeping:** `undo [n]`, `restart`, `history`, `checkpoint save|load|delete|list`,
  `note`/`notes`, `report [--json]`, `export`. Once solved, the harness checks the solution
  with an independent `SolutionValidator` replay and writes `solution.lua`. The report scores
  efficiency against the best known solution (`legacy/solution` or the hall of fame) and
  counts commands, undos, restarts, deaths and errors.
- **`--anonymous`** hides the level name, so the agent can't recall a walkthrough.
- **`scripts/play-agent.ps1`** sets up a run folder under `solver/runs/` (git-ignored) and
  writes the prompt from `agent-prompt.md`. It starts `claude -p` with only `Bash(ffgame:*)`
  allowed and every file and web tool disallowed, then collects `transcript.txt`,
  `report.json` and a line in `solver/runs/results.csv`. It runs on a Claude Pro/Max plan
  through Claude Code; no API key is needed. `-Agent none` only prepares the folder, for
  playing by hand or with another agent CLI.

## Verified

- `HarnessTests.cs`:
  - every reference solution replays to solved through `Game`;
  - the map shows every row and object on all 82 levels;
  - the Router moves only the fish on every level;
  - condition parsing works;
  - `search` returns the shortest answer and proves impossibility;
  - `solve` from the middle of `start` returns the optimal remaining 34 moves;
  - the CLI works across invocations, with undo, checkpoints and report efficiency 1.0;
  - track gating, an atomic push, death then undo, and anonymous mode.
- Full suite: 1576 passed, 1 skipped.
- **Playtest on `wc`** (best known 100), macro track, played as an agent would:
  - `push b right 2 --fish big` looked sensible but leaves the level unsolvable. `solve` in
    the full track proves it in 0.1 s (4,910 nodes, also with `--safe`). Pushing b by one
    cell is correct: `solve` from the start finds the optimal 100.
  - The macros reproduced the optimal opening exactly (`dddr` + `push b right --fish big`
    = `dddrURRURRRR`).
  - Fixed during the playtest: an exhausted search used to print only "NO SOLUTION FOUND";
    it now says the position looks lost and to undo. `new --quiet` now omits the map.
    Pinned by `Cli_SolveSaysWhenThePositionIsLost`.
- The rule text was checked against the engine with probes. One wrong claim ("a load
  lowered gently does not kill") was caught and replaced: swimming down while carrying
  usually kills.

## Open

- **No real agent run yet:** the `claude` CLI isn't installed on this machine. The first
  real runs (raw / macro / full, with and without `--anonymous`, a few levels of increasing
  difficulty) will show where agents actually get stuck.
- The macro track only flags dead ends that `StuckAnalysis` sees (walled in). A cheap
  "is this still solvable?" oracle would be too much help for that track. It is the main
  difference from `full`.
- Possible next steps:
  - an MCP wrapper, so the commands become typed tools;
  - `--json` output for every command;
  - a shared skill library across levels (notes that carry over, as in Voyager);
  - a "continual harness", where the agent proposes its own macros.
