# 088 - windoze replay: the unrecorded push and the fish facing

2026-12-03

In windoze's watchable replay the extra couple (the bonus window's old fish) often faced
the wrong way, didn't swim and jumped from cell to cell. The physics was fine (the
replay still solves); two display bugs added up.

## What was done

- **Cause 1: the script never handed over control.** windoze's `code.lua` switches to
  the extra couple when `big:getTouchDir()` and `bonuslevel:getTouchDir()` are both set,
  i.e. after the big fish pushes against the bonus window and is blocked. A blocked move
  records nothing, so `legacy/solution/windoze.lua` has no such move (moves 0-162 are
  all real moves; the big fish's last one, `U`, would be blocked if repeated). In replay
  the script stayed at `resit = 0` and kept the extra couple busy every round. Replay
  drives a recorded symbol despite `busy` (035), so the moves happened, but
  `Rules.getAction()` reported `"busy"`: the held `turn` pose instead of swimming, and no
  slide offset.
- **Fix 1: the replay plays the push itself.** When the next symbol drives a busy extra
  fish (`Controls.waitsForScript`), `ReplayScene.tick()` plays one blocked push per round
  instead (`Room.replayTouch` → `Controls.touchForScript`): over the fish that can drive
  and the directions they face (no turning) where a push is blocked and only records a
  touch (`Rules.isTouchOnly`/`touchIfBlocked`, the `setTouched` branch of
  `actionMoveDir`), the fish of the previous move and its direction first. On windoze
  that is the big fish's `U` again, and the script switches on that round: the extra
  couple unbusy, the normal fish busy, `checkActive`, fast falling, the bonus dialogs.
  If no candidate makes the script let go, the move is driven anyway, as before. Only
  extra-fish kinds (`isExtraFishKind`) trigger this, so other levels and the headless
  validator are unchanged.
- **Cause 2 / fix 2: a held pose wasn't redrawn after a turn.** `ModelAnimator.sync`
  only re-set the body picture when the anim name changed. A busy fish that turns goes
  held `turn` → running `turn` → held `turn` (the side flips at the start of the next
  round, in `Rules.changeState`), so it kept the old side's picture; each sync also
  re-armed the trigger window, so it never fell back to `rest`. It now redraws on a side
  change too, as the original draws the current side every frame. This alone fixes the
  facing.
- **Test:** e2e `15-windoze-replay` drives the replay round by round: solved, one push
  round before move 163, the extra couple never busy while it moves, the normal fish busy
  until both are out, and every fish's body frame on its facing side. With fix 1 off it
  fails on the first three; with both off also on the facing (`right/body_turn_00` on a
  fish facing left, from move 209). Full suite 15/15.

## Open for next time

- The solver doesn't model the phase switch either (solver docs/001, its `IsScripted`
  list): a windoze search could mix the two couples' moves. The plan for a phase-aware
  window optimiser is still open.
