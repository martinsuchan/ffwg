# CLAUDE.md: Fish Fillets 2 solver

Solver for the closed-source sequel: rules ported to Rust (`rust/`, crate `ff2solve`) plus search.
Overview and commands: `README.md`. Log: `docs/README.md`.

## Build and test

```
cd ff2/rust
cargo build --release
cargo test --release      # ~90 s; needs ff2/levels, see below
```

`scripts\build-ff2.ps1 -Pgo` also builds `target\pgo\ff2solve.exe` with a profile of its own searches: about
15 % quicker by layers, 4 % by A*. Use it for long searches; build it anew after every change.

## Source map (`rust/src`)

| File | What |
|---|---|
| `level.rs` | Room as exported, enums, constants of the species |
| `reference.rs` | Literal, slow port of the rules, with addresses of the game's functions. The yardstick |
| `physics.rs` | The same rules on bit sets, for searching |
| `codec.rs` | Packed states: layout (items + stars, interned) and critters |
| `estimate.rs`, `stuck.rs` | Lower bounds; items that can never move again count as walls |
| `contact.rs` | Lower bound for rooms where an object has to be moved: moves until anything touches its heap |
| `search.rs` | Parallel A*, with options for quick inexact searches |
| `layers.rs`, `table.rs` | Exact search by layers within a known length, and its table of a few bytes per state |
| `near.rs`, `improve.rs` | Shortening a known solution |
| `store.rs`, `solution.rs` | Solution files, text form, check of a solution by the reference |
| `smooth.rs` | Puts the moves of a solution in an order that is easier to follow, same length |
| `keys.rs` | Solutions as keys to press in the game (`solutions/moves/`, generated) |

## Invariants

- **`reference.rs` must match the game, `physics.rs` must match `reference.rs`.** A changed rule goes into
  both, and into a drawn test in `tests/rules.rs`. `tests/profile.rs` (solutions the game itself
  accepted), `tests/differential.rs` and `tests/random.rs` must stay green. For a thorough run set
  `FF2_WALK_STEPS=100000` and `FF2_RANDOM_ROOMS=60000`. The random rooms find what the game's rooms are
  too tame for: shared cells, falls out of the room, bounds one too high.
- **Only solutions that the game can play back count.** It stores counted moves only: no turn by hand, no
  step of a crab in vain (`docs/game-bugs.md`, 5 to 7). `solution::verify` plays the moves literally. There are
  three sets of rules: `Rules::new` tries both looks of a snail where the look matters, so its bounds hold but a
  solution may not play back; then `solve` searches again with `Rules::strict`, where looks are part of the state.
  `Rules::with_uncounted` (`--uncounted`, `solutions/uncounted/`) allows all a player can do.
- **A move can have two results** under all but the strict rules: after `Room::step` call `Room::turned`
  until it gives `None`. Every search has to, or it proves nothing.
- **A working `physics::Room` must behave as a new one** after `undo`, `load` and `load_critters`: the
  searches reuse one room for millions of states. Movers can overlap (a load sunk into a fish), and the game's
  grid then depends on the moves before: `State::odd` holds the cells where it is not the plain one, and
  a layout ends with their number. Any change to how the grid is drawn needs `tests/random.rs`.
- **With shared cells things can go through others** (`docs/game-bugs.md`, 1 and 6), but only in rooms with a
  crab or a snail (`Rules::may_share`). There no item counts as a wall in a bound for the whole room. States
  with something inside a wall, or with a hole in one, are left out of every search.
- **The estimate must never be too high and must not drop by more than one per move**
  (`tests/estimate.rs`). Both found real mistakes before; do not weaken that test.
- **`windows/` (not in git) keeps windows `improve` found to have no shorter way.** Each file carries a
  fingerprint of its room from a short random walk, rules and bounds included. After a change of the rules
  or of a bound, raise `WINDOWS_VERSION` in `improve.rs`, or old files may skip windows that now have a
  shorter way.
- **"Proven" means an exhausted exact search** (`Options::exact`, or `layers`). Both keep the same states;
  `tests/layers.rs` compares every layer, so a rule of pruning goes into both. Weighted searches,
  searches with penalties, `near` or `critters` restrictions never prove anything about a room.
- Every stored solution was replayed by `reference.rs` (`store::record` does that). Do not edit
  `solutions/`, `docs/ff2-results.*` or `docs/ff2-level-map.svg` by hand.
- **The repository is public; the game's data stays out of it.** `levels/` and `tests-data/` are in
  `.gitignore`. No decompiled code, keys or drawn rooms of the game in docs or tests; rules are stated in
  our own words. The player profiles are private and irreplaceable: read copies, never write to them.
- Tests that need the rooms skip without them, so run the suite with the rooms extracted.
- New milestones go to `docs/NNN-YYYY-MM-DD-slug.md` and its index, not into this file.
