# 013 - Solutions read off videos

**Date:** 2026-12-22

Three rooms had no solution here: 80, 103 and 104, and these are the ones whose stars are hardest to
get. Videos of them show the game playing a solution back, and that can be read by a program.

```
python ff2/tools/video_solution.py <url or file> <room number> --out <file>
```

- **`video_solution.py`** takes the video (with yt-dlp for a URL, into a temporary folder that it removes),
  finds each change of the move counter and cuts out the board as it lay just before the next change.
- **`rust/examples/transcribe.rs`** tries every critter and direction in the simulator for each move and
  keeps the rooms that look most like the pictures. Objects are compared with how they looked at the start.
- **The result is checked** by the literal rules. A move read wrongly hardly ever ends in a solved room.

**Result.** All three rooms, each with all its stars and nothing uncounted needed. The game's own
playback code, run on these moves, solves the rooms too. Reading takes a minute or two a room.

| Room | Moves from the video | Stars | Record |
|---|---|---|---|
| 80 Get the Aliens | 1,598 | 2 of 2 | 818 |
| 103 Ice Houses | 1,714 | 2 of 2 | 338 |
| 104 Submarine Dock | 797 | 1 of 1 | 449 |

**Limits.** Tried on three videos of one author. The script finds the frame of the room and reads the
move counter above it; this expects 16:9 videos of the game's playback that show the whole room. A video
of live play, with moves taken back or loaded, would not do.

**Stored.** At the owner's wish the three solutions are now in `solutions/` and in the results, so every
one of the 112 rooms has a solution with all stars. They were read off the videos of the
[Blue Camel](https://www.youtube.com/@Lemacazul) channel (10.08, 8.08 and 10.09): they are that author's
solutions, not results of our searches. `transcribe <room> <file> --store` stores such a file.

**Open.** All three are far longer than the records and can be shortened. (Shortened the same day:
see [014](014-2026-12-22-improve-until-idle.md).)
