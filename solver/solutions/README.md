# Solver-found solutions

Solutions the solver produced and that are worth keeping: **shorter than the
archive's** (Brian Raiter's *Fish Fillets Solution Archive*), or the solver's own independent answer for a
level it solved outright: `briefcase`, `gems`, `computer`, `labyrinth`, `ufo`, `elevator1`, `elk`
and `cellar`, all as long as the hall of fame's and proven shortest, and `ending`, the bonus level
"At Home", which neither the archive nor the hall of fame has. One file per level,
named after the **real** level even when the search ran on a hand-simplified copy
— the move string is only kept here once it has been replayed against the real
one. In the game's own format:

```lua
saved_moves = 'uuuuuulllDDDRRR...'
```

Same flat symbol string the game records and replays (docs/021), so a file here
can be dropped straight into the browser port or checked with either solver:

```
..\rust\target\<triple>\release\ffsolve-rs.exe verify <level> --moves <string>
dotnet run --project ..\src\FishFillets.Cli -c Release -- verify <level> --moves <string>
```

`ffsolve-rs improve <level> --out solutions\<level>.lua` (or C#'s `ffsolve`) writes
them. A verified shorter one is promoted right away, without waiting to be asked, into
`legacy/solution/<level>.lua`, where the web sandbox replays it. The archive's original then
moves to `legacy/solution/old/`.
`Corpus.TryReadOriginalSolution` still reads the original from there, for the
tests pinned to the original move strings. The results' `bundled` column shows
what `legacy/solution/` holds now.

Every file here has been replayed end to end and reaches *Solved*; the
`improve` command refuses to emit a solution that doesn't.

Before a solution is promoted, `ffsolve smooth` reorders its moves at the same
length: the original's moves where they fit, elsewhere fewer fish switches
([`../docs/031`](../docs/031-2026-11-23-smooth.md)). The files here are smoothed.

## Promoting a shorter solution

No need to ask first; report it afterwards and commit only when asked.

1. `ffsolve-rs verify <level> --moves <found>` says *Solved*.
2. `ffsolve-rs smooth <level> --from <found>.lua --out <smoothed>.lua`, then verify the
   smoothed file again.
3. Copy it to `solver/solutions/<level>.lua` and `legacy/solution/<level>.lua`; move the
   archive's original to `legacy/solution/old/` if it isn't there yet.
4. `ffsolve-rs results --rebuild` refreshes the `bundled` column. Window-optimiser
   solutions never go into a ff1-results.csv row (plain A\* only, [`../docs/042`](../docs/042-2026-12-09-estimates-and-a-star-only-results.md)).
5. Regenerate the Rust golden files that replay `legacy/solution` (from `solver/rust`,
   with `UPDATE_BASELINE=1`): `cargo test --release -p ff-search` (heuristic, window and
   smooth golden) and `-p ffsolve --test trace_golden`. Only the promoted level's blocks
   may change. A level's first promotion also raises the `old/` count in
   `ff-physics/tests/corpus.rs` (`Solutions::count`). Then the full
   `cargo test --release` must pass.
6. Web: `scripts\test.ps1 -Filter 06-solutions` and `-Filter 13-solution` (the web
   replay must also say *Solved*).

See [`../docs/003`](../docs/003-2026-08-14-window-optimizer.md) for how they were
found and how they compare to the hall of fame (`../docs/worldfame.lua`).
