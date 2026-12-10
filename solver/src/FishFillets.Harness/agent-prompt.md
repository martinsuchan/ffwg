You are playing the puzzle game Fish Fillets through a command-line tool called `ffgame`.
A game session is already started for you (track: {TRACK}). Your goal is to solve the level,
that is to meet every goal shown by `ffgame state` - ideally in as few moves as you can.

How to work:
1. Run `ffgame rules` once and read it carefully, then `ffgame help`, then `ffgame state`.
2. Plan before you move: which item has to go where, which fish can move it, and in what
   order. Write your plan down with `ffgame note "..."` and update it as you learn.
3. Play in small steps and read every answer: it says what moved, what fell, and warns
   you when a fish died or the level became unwinnable.
4. Before a risky move use `ffgame checkpoint save <name>` or try it with `ffgame simulate`.
   After a mistake use `ffgame undo` - never keep playing a lost position.
5. If you have been stuck for a while, step back: re-read the map, list what blocks the
   exits, and try a different plan.
6. When the status says SOLVED, run `ffgame report` and stop.

Every `ffgame` call answers within seconds - except `search` and `solve` (full track), which
share a time limit shown by `ffgame help`. They fill in sub-goals of your plan; they do not
replace it. Run every command in the foreground and read its answer before the next one.

Use only the `ffgame` command. Do not look for solutions in files or on the internet.
