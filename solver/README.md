# Fish Fillets solver

A console app that solves Fish Fillets levels — finds a solution for a level, or
proves the shortest one. No UI, no rendering, no dialogs, no scripting: just the
puzzle simulation (moving, pushing, falling, dying, escaping) and a search over
it.

It exists twice, with the same commands, counts and output files:

- **`ffsolve-rs`** ([`rust/`](rust/README.md)), a 1:1 Rust port and the **primary
  solver**: faster, and it fits several times more states in the same RAM. New
  solver work happens here. See [Rust port](#rust-port-ffsolve-rs) below.
- **`ffsolve`** (C#/.NET 11, `src/`), the original and now the frozen reference
  (it matches Rust at the tag `rust-parity`). It is still the only home of the
  editor `ffedit`, the agent harness `ffgame` and the experimental solvers
  (`--macro`, `--items`, `--layouts`, `--view`).

Separate from the browser port in `web/`, which is a different effort with a
different goal. The two share the game's rules and its level content, nothing
else. See [`docs/`](docs) for this tree's log, and the repo-root `docs/` for the
port's.

**Status:** the physics port is verified (all 82 recorded reference solutions
replay to *Solved*). 29 levels are solved to **proven** optimality (music and steel since
docs/047; ufo, computer, labyrinth and hanoi since docs/050; elevator1, elk and cellar since docs/051; briefcase since docs/052; broom since docs/053; magnet since docs/059); 15 have solutions shorter
than the archive's (Brian Raiter's *Fish Fillets Solution Archive*, kept in
`legacy/solution/old/`). `ffsolve results` is the live scoreboard.

## Layout

```
solver/
  src/FishFillets.Physics/   the rules: Level, Room, ApplyMove, IsSolved
  src/FishFillets.Search/    A*, the window optimiser, the level reduction, the smoother
  src/FishFillets.Cli/       the `ffsolve` console app
  src/FishFillets.Editor/    `ffedit`, a WPF editor for simplifying levels
  src/FishFillets.Harness/   `ffgame`, a text CLI for AI agents (or people) to play levels
  tests/                     MSTest suite (dotnet test)
  rust/                      `ffsolve-rs`, the Rust port of Physics + Search + Cli (see below)
  levels/                    exported level geometry (checked in, 82 levels) + images.json for the live view
  scenarios/                 hand-written item scenarios (.lvl), played by tests and ffgame
  solutions/                 solutions shorter than the archive's
  docs/                      milestone log, hall of fame, ff1-results.csv, window-results.csv
  report/                    summary page of the results (index.html cs, en.html), pictures by render-levels.py
```

## Getting started

For the Rust solver see [Rust port](#rust-port-ffsolve-rs) below (needs Rust,
`scripts\build-solver-rs.ps1`). The C# tree needs the
[.NET 11 SDK](https://dotnet.microsoft.com/download). From the repo root:

```
scripts\build-solver.ps1              # build + run the tests
scripts\build-solver.ps1 -Publish     # Native AOT exe, smoke test, then tests
```

Everything below is written as `ffsolve <command>`; `ffsolve-rs` takes the same
commands and options (except the C#-only ones named in the Rust section). Without a
published binary, run the C# tool from `solver/` as:

```
dotnet run --project src\FishFillets.Cli -c Release -- <command> [options]
```

`-Publish` puts a self-contained `ffsolve.exe` in
`src\FishFillets.Cli\bin\Release\net11.0\<rid>\publish\`. It starts fast (no JIT
warm-up: `verify --all` takes 70 ms instead of 355 ms), but **for long searches the
JIT build is faster** — about 15-20% on `wreck`/`society`, thanks to dynamic PGO
([docs/016](docs/016-2026-11-13-dotnet-11-upgrade.md)). So use the exe for quick
commands and `dotnet src\FishFillets.Cli\bin\Release\net11.0\ffsolve.dll` (or
`dotnet run -c Release`) for anything that runs minutes. Publishing needs the
**"Desktop development with C++"** workload in the Visual Studio Installer;
nothing else here does.

**On Linux** (e.g. a VM for long searches) everything except the WPF editor
`ffedit` runs: build the CLI project rather than the solution, and call `dotnet`
directly, since the scripts are PowerShell for Windows. `--view` needs the
editor; without it the search runs on with no window.

```
dotnet build src/FishFillets.Cli -c Release
dotnet test tests/FishFillets.Physics.Tests -c Release
dotnet src/FishFillets.Cli/bin/Release/net11.0/ffsolve.dll solve society --memory max
```

Native AOT on Linux needs `clang` and `zlib1g-dev` (`dotnet publish src/FishFillets.Cli -r linux-x64 -c Release`).

## Rust port (`ffsolve-rs`)

`rust/` is a 1:1 port of `ffsolve` to Rust ([docs/043](docs/043-2026-12-10-rust-port.md)).
It takes the same commands and options, expands the same states, and writes the same files.
It was about 1.2x faster on A\* (1.76x on physics) at the port and fits about 13 % more
states in the same RAM; the Rust-only pass of [docs/045](docs/045-2026-12-11-rust-performance-pass.md)
added 1.22x serially and 2x at 12 threads, and the physics pass of
[docs/046](docs/046-2026-12-11-rust-physics-pass.md) another 1.5x serially (same counts, same states per GB).
The memory pass of [docs/047](docs/047-2026-12-12-rust-memory-pass.md) keeps the counts but
stores states in a smaller key (position tables, a shared table of item layouts) and a
leaner store: 1.5x to 3.3x more states in the same budget (serial ~5 % slower, 12 threads 4–9 % faster).
Not ported: the editor, the harness, `--view`, `--macro`, `--items` and `--layouts`.
Since [docs/048](docs/048-2026-12-12-rust-workbooks.md) it writes the xlsx workbooks too,
on every save, as C# does. Needs Rust (`rust-toolchain.toml` pins the version). From the repo root:

```
scripts\build-solver-rs.ps1                 # build + tests + verify smoke, this machine's target
scripts\build-solver-rs.ps1 -Target all     # win-arm64, win-x64, linux-arm64, linux-x64
scripts\compare-solvers.ps1                 # interleaved C# vs Rust benchmark (-Mode suite|physics|long)
solver\rust\target\<triple>\release\ffsolve-rs.exe solve society --memory max
solver\rust\target\<triple>\release\ffsolve-rs.exe solve ufo --layers --memory max     # prove the known solution shortest
solver\rust\target\<triple>\release\ffsolve-rs.exe solve steel --corridor --no-record   # A* only near the best known solution
```

Rust only: `solve <level> --corridor [--margin N] [--corridor-from FILE.lua] [--corridor-json PATH]`
searches the level narrowed to the cells its best known solution uses (grown by `--margin`,
default 1; the rest walled off). A heuristic, not a proof: never recorded in ff1-results.csv, and
the answer is replayed on the original level and kept only if it solves it
([docs/044](docs/044-2026-12-10-corridor-search.md)).

Rust only: `solve <level> --layers [--bound N]` answers one question, layer by layer:
is there a solution of at most N moves? The default N is one less than the known solution,
so a "no" proves that one shortest. It needs a known length, but only 3-9 bytes per state
where A\* needs 22-25, and it is faster, so it is the first choice for proving a level that
A\* cannot finish ([docs/050](docs/050-2026-12-18-layer-search.md),
[docs/051](docs/051-2026-12-19-turn-with-the-step.md)). A lower `--bound` is
cheaper and still proves a lower bound. Takes A\*'s `--seconds`, `--memory`, `--nodes`,
`--threads`, `--no-*`, `--out`, `--progress`, `--quiet` and `--no-record`. With `--bound` at
the known length it finds a shortest solution of its own. `--table GB` makes the
main table in that size at once, for searches that just fit: it grows by itself otherwise,
and the old and the new table then exist side by side. `--table-layouts N` says how many
item layouts to make it for, if the level has more than 2.6 million. `--forget` lets that table
drop its oldest states once it is full, for searches that do not fit at all: the answer stays
right, but some states are searched twice ([docs/053](docs/053-2026-12-19-forgetting.md)). A finished run is recorded in
ff1-results.csv with method `layers`; a stopped one is not. Its status is `solved` if the search
found the solution itself, `known solution proven shortest` if it only showed that nothing
shorter exists.

`solve briefcase --layers` is special: a tutorial plays a part of that level itself, and this
search counts its moves ([docs/052](docs/052-2026-12-19-briefcase-tutorial.md)). The other
searches and `improve` refuse the level.

Linux binaries are cross-built with `cargo-zigbuild` (needs `zig`, glibc 2.28 or newer)
and run as `./ffsolve-rs` with the same commands. API and port notes are in
[rust/README.md](rust/README.md).

---

# Commands

## Global options

Accepted by every command:

| option | default | meaning |
| --- | --- | --- |
| `--levels <dir>` | `<repo>/solver/levels` | where level JSON lives |
| `--solutions <dir>` | `<repo>/legacy/solution` | the game's recorded solutions |

Both are found by walking up from the executable, so commands work from any
directory. Point `--levels` elsewhere to work on a separate set of edited levels.

## `solve` — search a level from scratch

```
ffsolve solve <level> [options]
```

A\* over settled states. At weight 1.0 the answer is **provably shortest**: when a
finished room is popped, everything cheaper has already been explored, so no
shorter solution exists.

| option | default | meaning |
| --- | --- | --- |
| `--seconds N` | none | give up after N seconds |
| `--memory M` | `auto` | run until memory runs out, not to a guessed node count ([docs/041](docs/041-2026-12-09-memory-limit.md)). `auto`: for a PC still in use. Up to 3/4 of the RAM free at start, leaving at least max(4 GB, 15 % of RAM) free. `max`: for a PC left to the solver. Runs until ~1 GB is left (file cache included) or Windows starts paging the process out. `GB`, e.g. `12`: that much, with `max`'s checks. `off`: no memory check, and the node limit defaults to 20,000,000 as before. See *Memory* below |
| `--nodes N` | none | give up after N expansions (`0` = none). With `--memory off` the default is 20,000,000 |
| `--weight W` | 1.0 | inflate the heuristic. >1 drops the optimality proof. Rarely helps on its own — see `--work` |
| `--work N` | 0 | charge N extra per cell of a movable item on a fish's way out ([docs/013](docs/013-2026-08-17-reduction-fixes-and-work-heuristic.md)). Reaches levels A\* cannot; drops the optimality proof. Try 3, then 8 |
| `--no-stuck` | detection on | keep states where something is stuck for good. By default they are dropped: a fish that has to leave walled in, or a goal_out item that can never move again ([docs/020](docs/020-2026-11-13-stuck-detection-by-default.md)). Always sound; 61–63% of what plain A\* stores on wc and society. Switches itself off after ~1M expansions if it has neither dropped a state nor raised an estimate |
| `--no-merge` | merging on | keep identical items apart. By default physically identical items (same kind, shape, weight, facing, no goal) have their positions sorted in the state key, so rooms where they only swapped roles are stored once ([docs/022](docs/022-2026-11-14-merging-identical-items.md)). Changes no answer; gems proves its optimum in 0.49 M expansions instead of 2.93 M |
| `--no-skip-reversals` | skipping on | also simulate the opposite of the fast move a state was reached by. By default, after a turn or a step that moved only the fish, the opposite symbol is skipped before the physics runs: turning or stepping straight back returns to the predecessor, and turning round right after a horizontal step is never needed by a shortest solution ([docs/028](docs/028-2026-11-19-skip-reversal-moves.md)). Changes no answer's length; 1-6 % fewer expansions |
| `--no-stuck-dist` | distances on | keep the dead ends, but leave the estimate at the walls-only distances. By default the fish's distances out are measured with everything stuck counted as wall ([docs/021](docs/021-2026-11-14-stuck-walls-in-the-heuristic.md)) — admissible, and on library-type rooms, where an item wedges a shortcut, much tighter |
| `--macro` | off | search over decisions (travel, then one thing that changes the world) instead of key presses — see below |
| `--threads N` | all cores | expand nodes in parallel ([docs/019](docs/019-2026-11-13-performance-p1-p2-p4.md)). At weight 1 the answer and every count are identical to `--threads 1`, stuck detection included. `--work` and `--partial-order` run serially |
| `--out FILE` | — | write the solution as `saved_moves = '…'` |
| `--progress N` | 1 | progress line every N seconds (`0` silences) |
| `--quiet` | off | no progress lines |
| `--no-record` | off | don't merge the run into `docs/ff1-results.csv` |
| `--view` | off | watch the search live in a window — see below. Plain A\* only |
| `--view-seconds N` | 1 | search time between the window's snapshots (implies `--view`) |
| `--viewer PATH` | `ffedit.exe` beside ffsolve, else the editor's build output | the viewer to start (implies `--view`) |

```
ffsolve solve start                                  # solves in ~1.5 s
ffsolve solve stairs --seconds 600                   # runs until memory or time runs out
ffsolve solve cabin1 --work 3 --seconds 300          # give up optimality for reach
ffsolve solve cellar --out solutions\cellar.lua
```

### `--view`

Opens a read-only window (`ffedit --watch`, a separate process fed over a pipe) that
shows the search as it runs, so you can see what it spends its time on. Every
`--view-seconds` of search time it gets a snapshot: the board of the node being
expanded and of the **best node so far** (smallest h, ties to the larger g),
switchable, each with g/h and its move string, plus f, expanded, stored, rate and
memory. Models the reduction proves immobile are dimmed.

- **Pause / Step / Resume** in the window stop the search at the next snapshot
  (`Step` runs to the one after, then pauses again). The console prints
  `paused (viewer)` / `resumed`. A pause is not counted as search time: elapsed,
  rate and `--seconds` exclude it, and the search expands exactly the nodes it would
  have without the window.
- **Closing the window does not stop the solve**: it resumes if paused and finishes
  in the console. At the end the window shows the result and stays open.
- Plain A\* only (with `--threads` or without): `--macro`, `--layouts`, `--items`,
  `--all` and `--levels-list` refuse it. Console progress, `--out` and the results
  record are unchanged.
- It needs the editor built: `dotnet build src\FishFillets.Editor -c Release` from
  `solver/` (`scripts\build-solver.ps1` builds it too). ffsolve looks for
  `ffedit.exe` beside itself, then in the editor's `bin\Release` and `bin\Debug`
  output under the repo; not found, it says so and solves without the view.

```
ffsolve solve stairs --view --no-record
```

### `--macro`

An edge is *an inert route followed by one thing that changes the world* — a
push, a drop, or leaving the room — so the search stores states only at decision
points rather than at every cell a fish swims through. Cost is still counted in
symbols, so lengths stay comparable.

**It is not a proof.** A route may only end where the expansion says it may, and
that rule is argued rather than proven complete: it currently misses `wc`'s
optimum by 20 (`docs/008` has the measurements, and why every attempt to widen
the rule cost far more than it bought). So a `--macro` answer is a *solution*, not
a shortest one — `results` records no lower bound for these runs, and
"shortest among macro-expressible" means exactly that and nothing more.

Where it wins is reach: `start` goes from unsolved at 60 s under plain A\* macro
settings to solved in a second on a 150× smaller state space. The intended use is
as a **finder** on levels nothing else cracks, with `improve` shortening whatever
it returns.

Progress lines show elapsed, current bound, expansions, states stored, rate and
memory:

```
      45s  f=137  expanded    9,904,128  stored   10,698,584      220k/s     925 MB
```

**Memory is what runs out first**, not CPU. A stored state costs roughly 40-60 bytes
(`bench --suite` prints the exact figure), and each expansion stores about 1.35 states,
so 20 M expansions is about 1.5 GB. `society` ran 70 M expansions (95 M states, ~4.3 GB)
in 110 s on 12 cores.

So by default the search runs until **memory** runs out, not until a node count
([docs/041](docs/041-2026-12-09-memory-limit.md)). Every 4096 expansions, and with a fresh
reading at most every 200 ms, it checks the RAM free on the machine and its own private
bytes, and stops with `memory limit reached (<why>)` and the bound it reached:

| why | meaning |
| --- | --- |
| `budget` | the process holds its budget (`auto`: 3/4 of the RAM free at start; `--memory GB`) |
| `free RAM` | the RAM free on the machine is below the floor (`auto`: max(4 GB, 15 % of RAM), at most 1/4 of what was free; `max`/`GB`: max(1 GB, 3 % of RAM)) |
| `commit` | the commit charge is within the floor of the commit limit; past it allocations fail even with RAM free |
| `paging` | `max`/`GB` only: in two readings in a row, the process's private bytes are ahead of its working set by 0.5 GB or 3 % more than they ever were. Windows is trimming it: the first sign of paging |

On **Linux** the same figures come from `/proc` and the cgroup limits. Free RAM is
`MemAvailable`, which includes the reclaimable page cache, capped by any cgroup
memory limit (a container, a systemd slice). Private bytes are `RssAnon + VmSwap`,
so `paging` means the process is being swapped out. Linux usually overcommits: when
memory runs out, the OOM killer ends the process instead of an allocation failing,
so the floor is all that protects the search. With strict overcommit
(`vm.overcommit_memory = 2`), `commit` uses `CommitLimit − Committed_AS`.

"Free" is Windows' *available* memory, and that includes the **standby** list (the file
cache and SysMain's prefetch, shown as *Cached* in Task Manager). Windows gives it
back on demand without writing anything to disk, so `max` uses it as well.
Other programs then read their files from disk again, but nothing is swapped yet.

Before the visited set's bucket array doubles (4 bytes a slot, and the old array is
held while the new one fills), the guard checks that the new one fits. If it does
not, the table keeps filling at a load factor above one. Chains get longer and
lookups slower, but the last stretch of memory still holds states, where stopping
at the doubling would leave it unused. If an allocation fails anyway, the search
ends with `out of memory` and keeps the bound it reached.

### `--layouts`

A search over *item layouts* rather than fish positions: a node is a layout plus
which fish acted last, and the fish that did not act is carried as a **field** —
the cost of it standing at each square — that it pays from only when it next
acts, instead of being parked somewhere at every event. Edges are pushes, drops
and exits; every answer is replayed concretely and checked before it is reported.

**It is a finder, not a proof**, like `--macro` and `--items`: no lower bound is
recorded, and the length can exceed the model's own cost. A fish waiting *inside*
an event is tried only where a moved item ends, sweeps or comes to rest on it
("interaction" edges, which is what solves `wc`); a support handed over without
anything moving is not expressible yet. The counters it prints after the result
(layouts, entries, travel plans, bound and interaction edges, reconstruction
rejects, physics calls) are explained in `docs/024`.

```
ffsolve solve noground --layouts --no-record      # 44 moves (the optimum) in ~30 s
```

## `solve --all` / `--levels-list` — batch, in parallel

```
ffsolve solve --all [options]
ffsolve solve --levels-list gems,cabin1,steel [options]
```

Levels share nothing, so this is plain parallelism with no locking. `--all` covers
every level that has a reference solution, skipping `briefcase` and `windoze`
(their Lua scripting drives play, so a physics-only answer may not be reachable
in the real game). For briefcase use `--layers`.

| option | default | meaning |
| --- | --- | --- |
| `--parallel N` | `min(cores, 4)` | levels at a time |
| `--seconds N` | 60 | per level |
| `--memory M` | `auto` | as above, but **one budget for the whole batch** (all levels run in one process). When memory runs out, only the level holding the most stops. The others are left alone for 3 s while its memory is freed |
| `--nodes N` | none | per level; 20,000,000 with `--memory off` |
| `--weight W` | 1.0 | as above |
| `--work N` | 0 | as above |
| `--out-dir DIR` | — | write each solution found into DIR |
| `--progress N` | 10 | per-level progress, prefixed with the level name |

The default is 4 workers rather than the core count **because memory binds long
before CPU** — a hard level can hold 1.5 GB+. Raise it for a sweep of easy levels,
lower it for hard ones.

```
ffsolve solve --all --parallel 3 --seconds 900 --memory max
```

Results are saved after *each* level, so an interrupted batch keeps what it
finished.

## `improve` — shorten an existing solution

```
ffsolve improve <level> [options]
```

Re-solves windows of a known solution, splicing in anything shorter. This is what
found the four solutions shorter than the bundled ones. It only finds *local*
shortcuts — it preserves both ends of each window, so it can never discover a
globally different route ([`docs/003`](docs/003-2026-08-14-window-optimizer.md)).
It searches the windows of each pass in parallel with the main solver's state
table, skips windows already known to hold nothing, and matches a window's end
up to swapped identical items ([`docs/029`](docs/029-2026-11-19-window-optimizer-rework.md)).
Without `--moves` it starts from `legacy/solution/`, which holds the best solution known (root docs/085).

| option | default | meaning |
| --- | --- | --- |
| `--window N` | 16 | window length in moves. Bigger reaches further and costs exponentially more |
| `--stride N` | 1 | gap between window starts |
| `--nodes N` | 2,000,000 | per-window search budget (each thread holds one window's table) |
| `--threads N` | all cores | windows searched side by side; the result does not depend on it |
| `--seconds N` | none | stop after N s, keeping what was found |
| `--no-merge` | off | match a window's end state exactly, not up to swapped identical items |
| `--no-skip-reversals` | off | also simulate moves that undo a fast move |
| `--grow N`, `--max-window N` | off | after a full round at one size, grow the window by N and go again; stops after the first size at which a window hits a per-window limit, or at `--max-window`. The stride then defaults to N. That loses nothing: a window of the last size, starting anywhere, lies inside one of this size starting on the stride, and a window finds every shortcut inside it. In general a stride s at window W covers every stretch of up to W - s + 1 moves |
| `--grow-per-start` | off | with `--grow`: a window that hits a per-window limit blocks only its own start room, not the whole run. Larger windows from that room are skipped (logged as `blocked`); the others go on growing until every window of a size is blocked, or `--max-window`/`--seconds` ([docs/030](docs/030-2026-11-22-incremental-windows.md)) |
| `--own-length` | off | Rust only: each start finds the length of its window by itself, on a budget of nodes that grows from 20,000 up to `--nodes`; see [below](#improve---own-length--each-window-as-long-as-it-can-be) |
| `--idle N` | off | with `--own-length`: go on until N s bring no shorter solution. `--seconds`, if given, stays the latest end |
| `--symbols S` | all | only windows whose moves use just these symbols, searched with only these moves. For windoze, where the level script lets one couple move at a time: `udlrUDLR` searches the normal fish's parts and skips the bonus window's part and every window across a hand-over ([docs/034](docs/034-2026-12-03-windoze-bonus.md)). Use its own `--state` file: its barren windows are barren only under the restriction. Not with `--deep`; no window-results.csv rows |
| `--atomic S --atomic-touch P:T` | off | the solution's one stretch of moves in `S` is played as one move (written `#`): windows may span it and move it, and it may start only where fish model `P`'s blocked push leaves `P` and model `T` touched. For windoze: `--atomic wxyzWXYZ --atomic-touch 11:4` (with `--symbols udlrUDLR`) searches windows across the hand-over, the bonus part kept whole ([docs/035](docs/035-2026-12-03-atomic-hand-over.md)). Window indices in the logs are in that shorter string. Not with `--deep`; no window-results.csv rows |
| `--window-seconds N`, `--window-memory GB` | none | per-window limits, like `--nodes`: a window that reaches one gives up and reports how far it got. `--nodes 0` drops the node limit. The memory is the worker's state table and queue |
| `--order sequential\|spread` | sequential | the order windows are searched in: from the start of the solution to its end. `spread` starts one window per thread at 1/(t+1), 2/(t+1)... of the solution, then always the middle of the widest stretch not yet searched, so a run stopped early has sampled the whole solution evenly. A finished round gives the same result in either order |
| `--heuristic full\|walls\|manhattan` | full | the window search's lower bound. `walls`: each fish's distance to its target around the walls, facing included (the walls-only BFS of the main solver's exit bound). `full`: that, or the item furthest from its target if more (sideways and up it moves only when pushed, one cell a move; down is free; sliding out over the border is free). `manhattan`: straight lines, as before docs/029's rework. All are admissible |
| `--state FILE` | — | every window searched, appended as it ends. A rerun skips each window it covers: one ruled out, or one stopped by a limit no smaller than the current one. Windows are known by their two rooms and length, so they stay known after a splice elsewhere |
| `--resume` | off | start from the solution in `--out`, if there is one. `--out` is rewritten as soon as a window finds a shortcut, not only after a round, so stop and rerun the same command at any time |
| `--window-log FILE` | — | one line per window searched, to the console and appended to FILE as CSV (`level;window;pass;start;end;length;outcome;bound;nodes;stored;seconds`). `outcome` is `shortcut`, `none` (ruled out), `node-limit` or `time-limit`; `bound` is how far the search got: no path between the window's two rooms is shorter |
| `--moves S` | the bundled solution | improve this string instead |
| `--out FILE` | — | write the result; rewritten after every pass that shortens it |
| `--quiet` | off | as above |
| `--no-record` | off | don't put a shortened solution into `docs/ff1-results.csv`. A run that shortens nothing never goes there |
| `--no-window-record` | off | don't add the rounds to `docs/window-results.csv` (below) |

```
ffsolve improve barrel --window 18 --out solutions\barrel.lua
ffsolve improve hole --window 24 --stride 2
```

**No time limit** — it runs to fixpoint, which can take hours on a long level.

### `improve --own-length` — each window as long as it can be

```
ffsolve-rs improve <level> --own-length [options]
```

The other rounds use one window size for the whole solution, so a stretch that is cheap to search never gets
longer windows than the dearest one. Here each start begins at the usual length, grows by a quarter after a window
that holds nothing, and shrinks after one that takes too many nodes. The gains that save most together are
spliced in. When a pass finds none, the nodes per window grow 2.5 times, up to `--nodes`. It ends when a pass at
that limit finds nothing, or when one window rules out the whole solution, which is then a shortest one
([`docs/058`](docs/058-2026-12-23-windows-of-their-own-length.md)).

- `--state` works as for the other rounds, and the same file serves both.
- It does not combine with `--window`, `--stride`, `--grow`, `--max-window`, `--order`, `--symbols`, `--atomic` or
  `--deep`, and adds no rows to `docs/window-results.csv`.

```
ffsolve-rs improve map --own-length --idle 600 --nodes 0 --window-memory 2 --state map.state --out map.lua
```

### `improve --deep` — big windows only where shortcuts were found

```
ffsolve improve <level> --deep [options]
```

The plain mode tiles the whole solution with one window size and grows it everywhere,
so its big sizes are expensive everywhere. `--deep` searches only around the **sites**:
the stretches where the current solution already differs from the game's original
(`legacy/solution/old/<level>.lua`), found by lining the two up by the states they pass
through (`SolutionDiff`, the solver's twin of the web compare view). Each site is centred
in its window and padded by the same number of moves on both sides; each site climbs on its
own, as big as memory allows ([docs/032](docs/032-2026-12-01-deep-windows.md)).

| option | default | meaning |
| --- | --- | --- |
| `--deep` | off | this mode |
| `--pad N` | 0 | moves added on each side of a site at first (0: the window is the site itself) |
| `--grow N` | 4 | after a window that finds nothing, that site's pad grows by N/2 per side (at least 1) |
| `--sites a-b,c-d` | the diff | these spans (state indices into the starting solution) instead of the diff. They follow the solution through splices: an index past a splice shifts, one inside it widens to the splice's ends |
| `--reference FILE.lua` | `legacy/solution/old/<level>.lua` | find the sites against this solution instead |
| `--max-window N` | none | a window longer than N is not started |
| `--window-memory GB\|auto` | auto | `auto`: 3/4 of the physical memory free at start, split between the threads (also usable without `--deep`) |
| `--threads N` | 2 | as above; deep windows are big, so memory binds first |
| `--nodes N` | 0 (none) | as above |
| `--window-seconds N` | none | as above |

Everything else (`--seconds`, `--out`, `--resume`, `--state`, `--window-log`, `--heuristic`,
`--no-merge`, `--no-record`) works as in the plain mode.

- **Per-site scheduling, no rounds.** Each group of sites climbs independently: a window
  that holds no shortcut makes the same site's next window (pad + `--grow`/2 per side)
  available at once; a window that hits a per-window limit ends that site, even its first
  one. A free thread never waits for the others: it takes the **shortest** window available
  (then the leftmost), so a cheap site climbs fast while a big window runs. The console
  shows `start [a..b] len (site k, pad p)` for each job, the window's result, `this site
  grows no further` on a limit, and a `--- plan (...)` line at the start and after every
  splice (`S site(s) -> G group(s): R running, W waiting, B blocked, T too long, D done: ...`).
- **No overlapping windows in flight.** A window that overlaps a running one waits until it
  ends. So a splice never touches another running window; each is found again by its two
  rooms when it ends.
- **Splices** happen as soon as a window finds a shortcut (replayed first). Then the sites
  are taken afresh from the diff and every group not running starts again at the first pad:
  windows already searched are passed at once, so only those touching the new moves cost
  anything. `--out` is rewritten at once.
- **Merging.** Groups whose next windows overlap share one window (the union of their spans,
  at the smaller pad); windows that only touch stay apart, since they splice independently.
  A group that overlaps a running window does not merge with it; it waits.
- **Blocking.** A window that hits a per-window limit (now, or recorded in `--state`) is
  remembered by its two rooms. A window containing it would cost at least as much, so it is
  never started: that site stops growing, the others go on. Blocked sites take no part in
  merging.
- **Stops** when nothing runs and nothing is left to start (every group blocked, over
  `--max-window`, or its window is the whole solution and searched), or at `--seconds`
  (running windows are stopped).
- Windows searched are kept in memory for the whole run even without `--state`.
- A shortened solution goes into `docs/ff1-results.csv` as `deep, improved by N`. Deep runs are
  **not** added to `docs/window-results.csv` (its columns assume a round covers the whole
  solution); `--window-log` holds every deep window.
- A level without an `old/` original has no sites: pass `--sites` (or `--reference`).

```
ffsolve improve barrel --deep --state barrel-deep.state --window-log barrel-deep.csv --out barrel.lua
ffsolve improve map --deep --max-window 48 --seconds 3600
```

## `verify` — replay a move string

```
ffsolve verify <level>              # the level's bundled reference solution
ffsolve verify --all                # every reference solution (the regression check)
ffsolve verify <level> --moves S    # an arbitrary move string
```

Every solution the solver produces is already verified before it is reported;
this is for checking one by hand, or for confirming a solution against a
*different* level (see below).

## `trace` — every model's state after every move

```
ffsolve trace <level> [--out FILE]                  # the reference solution, move by move
ffsolve trace <level> --moves S | --from FILE.lua   # another move string
ffsolve trace <level> --walks K --length L --seed N # K random walks (blocked moves and deaths included)
ffsolve trace <level> --distances                   # also each fish's walls-only exit-distance field
```

JSON lines are the ground truth that `transformer/` (a second, independent
implementation of the rules: looped transformers with hand-written weights,
[docs/037](docs/037-2026-12-07-looped-transformer.md)) is checked against:

- a header line;
- then one line per move with `move`, `ok` and every model's
  `[x, y, left, alive, out, lost, deathRounds]`;
- with `--distances`, one line per fish with `RelaxedDistance.ToExit` on the
  walls-only grid, indexed `(y*w+x)*2+facing`, with -1 for unreachable.

A rejected move is recorded with `"ok":false` and leaves the state unchanged.
Physics is untouched: the command only drives `Room.ApplyMove`.

## `smooth` — reorder a solution so it reads like a person's

```
ffsolve smooth <level>                 # legacy/solution against legacy/solution/old
ffsolve smooth <level> --from F.lua [--reference R.lua | --no-reference] [--out F.lua]
ffsolve smooth --all [--write]         # every level whose original was replaced
```

A shortcut from `improve`, or an A* solution, is shortest but often switches fish on
nearly every move (`DdDdDdDd`). `smooth` keeps the length and changes only the order:

1. Where the solution and the reference (the game's original) pass through the same
   two states, and the reference needs no more moves between them, it takes the
   reference's moves (`luuu` → `uuul`) and locks them.
2. In what is left, it swaps a run of one fish with the next run of the other, or
   shifts one move by up to 8 places. A change is kept when the replay through
   it ends in the same state and the trace then passes through more of the
   reference's states, or the same number of them with fewer fish switches.

Both steps repeat until nothing changes. It is sound for the reason the window
splice is: equal state keys are interchangeable. As in A*, the keys merge identical
items that traded places, so such states still count as the same. It does no search and takes well
under a second on any level. `--write` puts a changed result into
`legacy/solution` and, where the level has one, `solver/solutions`. Details and
the first numbers: [`docs/031`](docs/031-2026-11-23-smooth.md).

## `results` — the scoreboard

```
ffsolve results              # every level, with the hall of fame alongside
ffsolve results --unsolved   # only what is still open, and how close the bound got
ffsolve results --rebuild    # refresh the file from the corpus, without searching
ffsolve results --rebuild --separator culture   # rewrite it for the local Excel
```

### The window optimiser's record

`improve` writes every round, one level at one window size, stride and bound,
to **[`docs/window-results.csv`](docs/window-results.csv)** and its workbook
`window-results.xlsx`. Window optimiser results go **only** there: `ff1-results.csv`
records plain A\* runs ([docs/042](docs/042-2026-12-09-estimates-and-a-star-only-results.md)).
A shorter solution it finds reaches the results table only through `bundled`,
once it is promoted to `legacy/solution`. A round run again replaces its row. A
resumed round counts the windows its `--state` file already knew.

An `improve --deep` run searches only the sites, not the whole solution, so it
writes one row of its own with **stride 0**. Its `window` is the largest window
it searched, `covered` stays blank, and the note says `deep`. The levels sheet
counts such a row towards the level's length now, its rounds, nodes and seconds,
but not towards `covered` or `complete up to`.

| column | |
| --- | --- |
| `level`, `window`, `stride`, `heuristic` | the round |
| `from`, `to` | solution length before and after it |
| `windows`, `ruledOut`, `shortcuts`, `limited`, `notSearched` | its windows: proven to hold no shortcut, shortened, stopped by a per-window limit, not reached before the run's time limit |
| `covered` | the longest stretch the round proved has no shortcut anywhere: `window - stride + 1`. Only when every window was searched and none was limited |
| `nodeLimit`, `windowSeconds`, `windowMemoryGb` | the per-window limits |
| `nodes`, `seconds`, `note`, `recorded` | the cost, and what to know about the row |

The workbook's **levels** sheet sums up each level: its length now (green when
it matches or beats the hall of fame), the longest stretch covered, the largest
window whose round finished, and the largest window tried with how many of its
windows hit a limit. The **rounds** sheet lists every row of the CSV.

The rows before 2026-11-21 were taken from the run logs. Those runs did not
log which windows hit their node limit, so they have no `limited` or
`covered`. Their note says so.

### The results record

The record is **[`docs/ff1-results.csv`](docs/ff1-results.csv)** (`results.csv` until
2026-12-21, as older log entries call it), written by the solver
itself — one row per level, in the order of the
[hall of fame](https://fillets.sourceforge.net/halloffame.php), the reference order of the
levels: its numbers 1–70 are the original game, 71–81 the levels added by players. A
hand-simplified copy follows the level it came from.
It records **plain A\* runs** (`solve`, `solve --all`) and finished `--layers` runs
([docs/050](docs/050-2026-12-18-layer-search.md)), as `method` says: `--macro`, `--items`,
`--layouts` and the window optimiser do not write here
([docs/042](docs/042-2026-12-09-estimates-and-a-star-only-results.md)).

| column | |
| --- | --- |
| `number` | the level's number in the hall of fame: its place in `docs/worldfame.lua`, which lists the levels in that order; blank for a simplified copy or a custom room |
| `name`, `derivedFrom` | the level; the real level it was simplified from, if any |
| `branch` | the game's own section name (`Ship Wrecks`, `Treasure Cave`…) |
| `best`, `bestAuthor` | the hall of fame (`docs/worldfame.lua`) |
| `bundled` | the solution shipped in `legacy/solution` |
| `our` | the shortest A\* has found, or `--layers` has proven |
| `width`, `height`, `items` | room size, and models excluding fish and fixed scenery |
| `proven` … `recorded` | the run: method, bound, expanded, stored, seconds, status |
| `growth`, `bytesPerState` | unsolved runs since 2026-12-09: how many times the expansion count grew per +1 of the bound near the end of the run (`1.10` = 10 % more per move), and the search's own bytes per stored state |

Only the run columns are recorded data — everything else is recomputed from the
levels and the hall of fame on every write, so the table cannot drift, and
editing those columns in a spreadsheet changes nothing. `--rebuild` forces that
refresh after `worldfame.lua` changes or a level is added.

Every write also produces **[`docs/ff1-results.xlsx`](docs/ff1-results.xlsx)**, the same
table as an Excel workbook, with the number as its first column `#`: counts as numbers with thousands separators, seconds
with one decimal, `recorded` as a real date, a frozen bold header row, an
AutoFilter on every column for sorting and filtering, and fitted column widths.
Its `bound %` column gives the proven bound as a share of the shortest known
solution (hall of fame, bundled or ours, whichever is shortest), so sorting by it
shows which unproven levels are closest to a proof.

**`time`** and **`memory`** show what A\* took on a solved level: the run's time, and
its stored states × bytes per state. On a proven level they are green. A solved run
from before 2026-12-09 recorded no bytes per state, so its memory stays blank until
the level is run again. On an unsolved level they show, marked `~`, an estimate of
what reaching that shortest known solution would take, at which point A\* either
proves the solution optimal or finds a shorter one. Both carry the last run's `growth` on from its bound:
`ratio = growth^(shortest − bound)`. Memory is `stored × ratio × bytesPerState`, and
time is `seconds × ratio` at the run's average rate. The rate falls as the table
grows (steel: 649k/s down to 442k/s), so read the time as a lower bound. Growth
changes from layer to layer, so read both as orders of magnitude, e.g. steel
`~41 min` / `~59 GB`. They stay blank where the level is proven, where the run has no
`growth` (runs before 2026-12-09, or too short to measure), and where the bound
already reaches the target. A finished `solve` that did not solve prints its growth.
It is a view only — the CSV stays the record that is read back and merged, and
what diffs in git — so editing the workbook changes nothing. Its bytes depend only
on the table, so it changes in a commit only when the results do. If it is open in
Excel, the solver prints a warning, leaves the new copy as `ff1-results.xlsx.tmp` and
carries on; the run is not lost.

In the printed table `*` marks proven shortest, and `~` marks a level where the
**bound alone reaches the hall-of-fame number**, which proves that number optimal
even though we never found the moves.

### Separator

A Czech, German or French Windows expects a CSV to use **semicolons**, and opens
a comma-separated one as a single column. So the file follows the local setting
(Region ► Additional settings ► *List separator*), and pairs it with the local
decimal separator — `171,6` seconds under `;`, `171.6` under `,`:

| `--separator` | |
| --- | --- |
| `culture` | whatever Windows is set to — the same one Excel reads with |
| `comma`, `semicolon`, `tab` | pin it explicitly |
| *omitted* | keep what the file already uses |

**The choice sticks.** Only a brand-new file follows the culture; after that,
writes preserve whatever separator the file has, so a solve run on a machine in
another locale never reflows the committed record. Reading detects the separator
from the header line and accepts a decimal comma or point either way, so a file
written in Prague opens correctly on an English machine and back again.

**Writes are protected.** They take an exclusive lock (`.results.lock`) across
read-modify-write, so two solvers running at once cannot drop each other's work;
the previous table is kept as `ff1-results.csv.bak`; the new one is written to a temp
file and renamed over the target, so a crash cannot leave a half-written record.
Merging keeps the best of each dimension independently — shortest solution, and
separately highest bound — so re-running is always safe. If the CSV is open in
Excel the rename fails; the solver says so and leaves the new table as
`ff1-results.csv.tmp` rather than throwing the run away.

## `reduce` — what the analysis can freeze

```
ffsolve reduce <level>
ffsolve reduce --all
```

Reports how many models the automatic analysis proves immobile. The `mobile`
count is exactly what goes into the state key, so it is the number to watch when
simplifying a level by hand.

## `info` — level facts

```
ffsolve info gems
```

Room size, model counts by weight, the move symbols and branching factor, goals,
and whether the freshly-loaded room is settled and solvable.

## `ladder` — incremental windows, measured

```
ffsolve ladder linux --from solutions\linux.lua --starts 400,460,500 --window 32 --max-window 64 --store-pruned
ffsolve ladder key --every 40 --window 32 --max-window 56 --threads 2 --log ladder.csv
```

For each start, grows the window by `--grow` (4) from `--window` to `--max-window` twice: a fresh search per
size, and one state table kept across the sizes (the ladder, re-scoring every stored state for each new target).
`--store-pruned` also keeps the children over the limit in the table. Prints both per size and the totals
(expansions, skipped, re-scored, seconds, table size); exits with 1 if outcome, bound or shortcut length ever differ.
Limits as in `improve` (`--nodes`, `--window-seconds`, `--window-memory`), charged to the whole ladder. An experiment,
not yet used by `improve` ([docs/030](docs/030-2026-11-22-incremental-windows.md)).

## `bench` — simulation throughput

```
ffsolve bench map --rounds 200
```

Replays a reference solution repeatedly and reports moves/sec and bytes
allocated. Allocation should stay at zero — if it doesn't, something in the hot
path regressed.

```
ffsolve bench --suite --out before.csv          # on the old build
ffsolve bench --suite --compare before.csv      # on the new one
```

Wall clock of fixed, node-limited A* searches (start, wc, cannons, wreck,
society, library; `--quick` runs only start and cannons), best of `--reps` (3).
Prints expansions/s, bytes per stored state (from the solver's own array sizes,
so exact) and the bound f reached, and with `--compare` the per-expansion
speed-up, the wall-clock ratio and the memory ratio against an earlier run —
flagging any level whose expansion count or bound changed, since then the search
itself changed, not just its speed. `--no-stuck` measures without stuck
detection. Short 12-thread runs vary by ±15%; use `--reps 7` before trusting a
small difference. Use it for every performance change
([docs/017](docs/017-2026-11-13-regression-suite-phase-2.md)).

---

# Working with modified levels

The editor writes an ordinary level JSON, so **a modified level is just another
level name**:

```
ffsolve solve hanoi-simple --seconds 600
```

If you saved it outside `solver/levels`, point the solver at that directory:

```
ffsolve solve my-level --levels D:\experiments\levels
```

Modified levels are deliberately *not* added to `levels/index.json`, so `--all`
and the test sweep ignore them.

**Before it searches**, `solve` replays the *original* level's own solution
against the modified room, which says whether you are still looking at the same
puzzle:

```
level      hanoi-simple (57x21)
source     'hanoi' - its 402-move solution still solves this room, so the edit
           kept the original path (and that is an upper bound)
```

A pass means the room is definitely solvable and you already have an upper bound.
A failure is **not** an error and does not stop the search — breaking the original
path is often the whole point of the edit, and the simplified room may well have a
different, shorter route. What it does predict is that an answer found here is
less likely to replay back on the real level, which is the check below.

**The important part:** simplifying changes the physics — a frozen item cannot
fall, a deleted one cannot be stood on — so a solution found on a modified level
is not automatically legal in the real one. Saved levels record where they came
from, and `solve` re-checks its answer against the original automatically:

```
solved: expanded 9,625, stored 15,629, f=34, 0.2 s
source     DOES NOT solve 'start' (move 4 ('r') is not possible) - this answer is
           only valid for the simplified room
solution   34 moves - verified, PROVABLY SHORTEST
```

That example is real: freezing one pillar in `start` gave a 34-move answer
against the real optimum of 54 — and it was worthless. Treat a modified level as
a way to explore; the `source` line is what says whether you found anything.

When the answer **does** replay on the original, it is recorded against that
level too — a move string that solves `gems` is a solution to `gems` whichever
room it was found in. The proof is not transferred, though: the simplified room
has a different state space, so the row is marked unproven, keeps the bound the
real level earned on its own, and names the room it came from in `source`. Save
the moves with `--out solutions\<real level>.lua`; they are not kept otherwise.

To check a solution against any level by hand:

```
ffsolve verify start --moves <the move string>
```

# Level editor

```
dotnet run --project src\FishFillets.Editor -c Release
```

A complete automatic reducer is not feasible — deciding whether an item can ever
move is as hard as solving the level ([`docs/004`](docs/004-2026-08-14-from-scratch-solver.md)).
But a person can see at a glance that a crate is scenery, and `ffedit` lets that
judgement be applied.

| action | how |
| --- | --- |
| select an item | click it, or pick it from the list |
| move it | arrow keys, or drag |
| **freeze into the wall** | **F** — cells stay solid, model leaves the state space |
| delete it | **Delete** |
| draw walls | toggle **Draw walls**, then click/drag; right-click or right-drag erases |
| erase walls | toggle **Erase walls**, then click/drag |
| **cut one cell off an item** | toggle **Erase tile**, then click cells of the selected item |
| **freeze by clicking** | toggle **Freeze on click**, then click any item |
| leave a tool | **Esc** (again to deselect) |
| save | **Save as…** — writes a level JSON and stamps the source level |

The tools are mutually exclusive and none of this is undoable, so only one click
behaviour is ever live at a time. **Erase tile** is scoped by the selection: with
an item selected only that item is cut, so a click that strays onto a neighbour
does nothing; with nothing selected the first click picks up whatever it lands
on. Cutting the last cell removes the model outright, and the anchor never moves,
so the cells that remain stay exactly where they were.

The status bar runs the real `LevelReduction` and builds the level through the
actual engine after every edit, so it shows the live **mobile-model count** and
reports overlapping models exactly as the solver would reject them. Watching
"mobile 7 → 5" is watching the search space shrink.

## Live view (`ffedit --watch`)

`ffedit --watch` is the window behind [`solve --view`](#--view); ffsolve starts it
and talks to it over its stdin/stdout (`ViewProtocol` JSON lines: `hello`, `tick`,
`done` in; `pause`, `resume`, `step` out). Started by hand it has no solver and
just says so. It is read-only:

- **board** of the shown node, in one of two modes (**P**):
  - *pictures* (the default when available): the game's own art - the room
    background and each model's picture at its cell (a fish at rest facing its
    way, a skeleton if dead), items the reduction froze under a light tint and
    hatch; a model with no picture is drawn as a square;
  - *squares*: fish in their colours with an eye on the side they face, dead fish
    grey, items the reduction froze dimmed and hatched;

  in both, out/lost models are left off and cells whose occupant changed since
  the previously shown board are outlined in yellow;
- **stats**: elapsed, f bound, the node's g / h / g+h, expanded, stored, rate,
  memory, run state, ticks received, plus the best node's g/h; the last 80 moves of
  the node's path with its length; after `done`, the result (or "solver
  disconnected" if the pipe closed first). The window stays open either way.

| key | button | does |
| --- | --- | --- |
| **Space** | Pause / Resume | pauses at the next snapshot, or resumes |
| **S** | Step | while paused: run to the next snapshot, pause again |
| **B** | Showing: current / best | node being expanded ↔ best so far (lowest h) |
| **C** | Copy moves | the shown node's whole move string to the clipboard |
| **P** | Pictures / Squares | the game's pictures ↔ coloured squares |

If the window falls behind, it draws only the newest snapshot.

The pictures come from `levels/images.json`, which `scripts\export-levels.ps1`
writes next to the levels (cell size, and per level its background and each
model's picture paths, relative to `legacy/`), with the PNGs read from `legacy/`
itself. A simplified level borrows its source level's pictures for the models it
left unchanged. Without an entry for the level, or without `legacy/`, the window
draws squares and the status bar says why.

# Agent harness (`ffgame`)

`ffgame` lets an AI agent, or a person, play a level move by move through a text CLI. It
is stateless: every call loads the session folder (`--session`, else `FFGAME_SESSION`,
else `./.ffgame`), replays the moves on the real physics, runs one command and saves. The
background and design are in [docs/038](docs/038-2026-12-07-agent-harness.md).

```
ffgame new wc --track macro      # raw = moves only | macro = + goto/reach/push/exit | full = + search/solve
ffgame new lift-light-lid        # a scenario (ffgame levels lists them), or any .json / .lvl file
ffgame rules                     # the rules, written for an agent
ffgame help                      # the commands of this session's track
ffgame state                     # labelled map, objects, goals
ffgame move R3u2                 # a number repeats the letter; stops at the first blocked move
ffgame push b right --fish big   # macro: swim to b and push it, all or nothing
ffgame search a.x=12 big.in      # full: shortest moves to a sub-goal, or proof there are none
ffgame solve                     # full: A* from the current position, replay-verified
ffgame undo 2 | checkpoint save x | simulate dD | note "..." | report --json | export
```

Once a level is solved, `solution.lua` is written to the session folder, and `report`
scores efficiency against the best known solution. `--anonymous` hides the level name.
The item scenarios in `solver/scenarios` ([docs/039](docs/039-2026-12-07-item-scenarios.md))
play like levels: their proven optimum is the reference, and the lesson is shown once
the room is solved, as a warm-up before real levels.

To run an agent, `scripts\play-agent.ps1 -Level wc -Track macro [-Anonymous] [-Model ...]`
builds `ffgame` and creates `solver/runs/<stamp>-<level>-<track>/` (git-ignored). It then
runs `claude -p` with the prompt from `src/FishFillets.Harness/agent-prompt.md`, allowing only
`Bash(ffgame:*)`; this works on a Claude Pro/Max plan, with no API key. It collects
`transcript.txt` and `report.json` and appends a line to `solver/runs/results.csv`. On the
full track the solver tools get at most `-SolverMaxSeconds` (default 60) per call and
`-SolverBudget` (default 600) per run; `ffgame new --solver-max S --solver-budget S` sets
the same limits by hand (none by default). `log.jsonl` records each command's run time
(`ms`), so `report` splits the elapsed time into the agent's own time and the commands'
(solver included) ([docs/040](docs/040-2026-12-08-harness-time-budget.md)).
`-Agent none` only prepares the folder, for playing by hand or with another agent CLI
(set `FFGAME_SESSION` to the run's `.ffgame` folder; the script prints the line).

# Tests

`scripts\build-solver.ps1` runs the regression suite (`dotnet test` with
`--filter "TestCategory!=KnownBug"`) — ~1,660 tests, under a minute. Run it after
any change to `FishFillets.Physics` or `FishFillets.Search`. It covers these things (see
[`docs/002`](docs/002-2026-08-14-test-project.md), [`docs/004`](docs/004-2026-08-14-from-scratch-solver.md)):

- **the corpus**, one case per level: all 82 recorded solutions must replay to
  *Solved*. This is what proves the port matches the real game.
- **invalid solutions**, that wrong answers are rejected — and at the right place.
  A validator that accepts every real solution is worthless if it also accepts bad
  ones.
- **individual rules**, in hand-built rooms: pushing by power, turning, falling,
  automatic escape, death by stress.
- **the level reduction**, checked against all 82 solutions — nothing it freezes
  may ever move during real play.
- **the results record**, that a run survives the CSV round trip, that a merge
  never loses a better result, and that the world-map parse still yields a branch
  for every level.
- **micro-levels** (`tests/.../Micro/Levels/*.lvl`, ASCII rooms of 5-30 moves,
  [`docs/015`](docs/015-2026-11-13-micro-level-regression-suite.md)): every solver
  variant against an independent full-state BFS, the heuristic and the pruning
  rules checked in *every* reachable state, and a node-count baseline
  (`Micro/micro-baseline.csv`, which also pins the exact effort on six proven
  corpus levels) that fails on regressions. Accept deliberate changes with
  `$env:UPDATE_BASELINE=1` and commit the CSV diff.
- **item scenarios** (`solver/scenarios/*.lvl`,
  [`docs/039`](docs/039-2026-12-07-item-scenarios.md)): one 10-20-move room per
  classic item situation (pushing, lifting, dropping, propping, handing over), each
  with a `# lesson:` and `# trap:` lines (`<moves> -> dead|lost|blocked`). The oracle
  confirms the optimum and that every trap fails the way it says, and the default
  A* must match the optimum. They are not in the solver matrix or the baseline.
- **the physics fingerprint** (`Micro/physics-digest.csv`,
  [`docs/017`](docs/017-2026-11-13-regression-suite-phase-2.md)): a seeded
  6,000-move random walk per level, off any solution path, hashed - any change to
  what any move does, from any visited state, shows up.
- **fuzzing**: a fixed-seed smoke run of random rooms against the oracle in the
  normal suite; violations are attributed to open findings by mechanism, anything
  unexplained fails. For hunting, run more rooms - each new kind of failure is
  minimised into a ready-to-commit `.lvl` under `%TEMP%\ffwg-fuzz\`:
  `$env:FUZZ_COUNT=20000; dotnet test solver\FishFillets.Solver.slnx -c Release --filter TestCategory=Fuzz`

Checks pinned to open findings carry `[TestCategory("KnownBug")]` and are
expected to fail until fixed: `scripts\build-solver.ps1 -KnownBugs` runs only
those. When a fix turns its rows green, delete the level's `known-bug:` entry.

`ffsolve verify --all` does the corpus half on its own, which is what
`build-solver.ps1 -Publish` uses to smoke-test the AOT binary.

The Rust port has its own suite (`scripts\build-solver-rs.ps1`, or `cargo test
--release` from `solver/rust`): the same corpus, physics digest, micro levels and
oracle checks, plus golden files that pin its outputs (heuristic values, keys,
window results, smoothed solutions, `info`, `trace`). See
[rust/README.md](rust/README.md#golden-files-and-baselines).

# Level data

`solver/levels/*.json` is generated from the game's own Lua by the browser port's
loader, and checked in so this project builds from a clean clone with no web
toolchain. Next to the levels the export writes `images.json`, the picture paths of
every level, which only the [live view](#live-view-ffedit---watch) reads; the solver
ignores it.
Regenerate both (needs Node and a working `web/` setup) only if level content
changes:

```
scripts\export-levels.ps1        # from the repo root
```
