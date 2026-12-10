# 040 — `ffgame`: solver time budget, command timings, honest simulation logging (2026-12-08)

## Why

The first long agent run (`corals`, full track, default model) took 76 minutes,
85 commands and 5 restarts, and did not solve the level. The log showed where the time went:

| | time |
|---|---|
| `solve` (4 calls, up to 300M nodes / 1500 s) | ~33 min |
| `search` (33 calls, 20M nodes each) | ~17 min |
| everything else, the model's own turns included | ~26 min |

Our A* does not solve corals either (results.csv: node limit after 250M nodes, 1083 s),
so half the run went to waiting for a search that could not succeed. The agent even ran
one `solve` in the background and scheduled a wake-up. The rest is the normal pace of an
LLM agent: one model turn per command, typically 10–60 s. Fast trial and error
belongs to `search`, which tries millions of positions per call.

The log also counted wrong. `simulate` plays the moves on the in-memory room and does not
roll them back before the log line is written, so the line carried the imagined moves as
`added`/`total` and the imagined `LOST` status. `report` then counted simulated deaths as
real ones. Separately, `play-agent.ps1` decoded `claude`'s UTF-8 output with the console's
OEM code page, so `×` and `–` came out as `├Ś` and `ÔÇô` in `transcript.txt`.

## What changed

- **Solver limits per session:** `ffgame new --solver-max S --solver-budget S` (0 or
  absent = no limit). A `search`/`solve` asking for more `--seconds` is cut down, and a
  note says so. Once the budget is used up, both commands refuse, while the rest of the
  game keeps working. Each solver answer prints `Solver budget left: X of Y s`, and `help`
  shows the limits. The time used is the sum of the solver commands' `ms` in `log.jsonl`.
- **`play-agent.ps1`** passes `-SolverMaxSeconds 60 -SolverBudget 600` by default and
  disallows `Monitor`, `ScheduleWakeup`, `CronCreate` and `RemoteTrigger`. The prompt says
  that the solver has a time limit and that every command runs in the foreground.
- **Timings:** every log line has `ms`, the command's own run time. `report` adds
  `toolSeconds`, `solverSeconds` and `agentSeconds` (= elapsed − command time: the model
  reading, thinking and waiting for its turns). `results.csv` gains `agentSeconds`,
  `solverSeconds` and `simulations`; an older file only has its header widened.
- **Simulations:** the log line now has `added` = committed moves only (0) and
  `status` = `simulated: <outcome>`. `report` counts them separately: `simulations`, and
  `simulatedDeaths` (not included in `deaths`).
- **Transcript encoding:** `[Console]::OutputEncoding` is UTF-8 while `claude` runs.

Tests: `Cli_ASimulatedDeathIsNeitherPlayedNorCountedAsADeath`, `Cli_SolverLimitsCutAndRefuse`.

## Open

- `transcript.txt` holds only the final answer. `claude -p --output-format stream-json
  --verbose` would record each turn with its timing, if per-turn analysis is ever needed.
- Logs written before this change have no `ms`, so their `agentSeconds` equals elapsed.
