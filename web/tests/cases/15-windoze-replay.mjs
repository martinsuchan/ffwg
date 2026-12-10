// windoze's watchable replay (docs/035): the switch to the extra couple is
// triggered by the big fish's blocked push against the bonus window, which a
// recording cannot contain (a blocked move records nothing). The replay plays
// that push itself before the first extra-fish move, so the live script hands
// over control exactly as in play: the extra couple is no longer busy while it
// moves, the normal fish are. And every fish shows the side it faces, also
// after a turn in a held (busy) pose.

import { gotoWorldmap, assert } from "../lib.mjs";

export const name = "windoze replay: script control swap + fish facing";

export default async function ({ page, baseURL }) {
  await gotoWorldmap(page, baseURL);

  await page.evaluate(async () => {
    const { loadLevelModels } = await import("/src/lua/levelLoader.ts");
    const levelData = await loadLevelModels("windoze");
    const text = await (await fetch("/legacy/solution/windoze.lua")).text();
    const moves = /saved_moves\s*=\s*['"]([^'"]*)['"]/.exec(text)[1];
    window.__game.scene.getScenes(true).forEach((s) => window.__game.scene.stop(s.scene.key));
    window.__game.scene.start("replay", { levelData, moves });
  });
  await page.waitForFunction(
    () => window.__game.scene.isActive("replay") && !!window.__game.scene.keys.replay.levelScript,
    { timeout: 30000 },
  );

  // Drive the replay round by round (the scene's own tick, paused clock) and
  // record what matters at each round.
  const r = await page.evaluate(() => {
    const s = window.__game.scene.keys.replay;
    s.setPlayState("paused");
    const models = s.engine.room.models;
    const index = (kind) => models.findIndex((m) => m.kind === kind);
    const small = index("fish_small"), big = index("fish_big");
    const extra = models.map((m, i) => (m.kind.startsWith("fish_extra") || m.kind.startsWith("fish_EXTRA") ? i : -1)).filter((i) => i >= 0);
    const fish = [small, big, ...extra];
    const isExtra = (c) => /[wxyzWXYZ]/.test(c);

    let touchRounds = 0;
    let firstExtraMove = -1;
    const busyWhileMoving = [];
    const wrongSide = [];
    const mainNotBusy = [];
    for (let round = 0; round < 20000 && !s.gameOver; round++) {
      const before = s.moveIndex;
      s.tick();
      if (s.moveIndex === before && s.scriptTouchAttempt > 0 && before < s.moves.length && isExtra(s.moves[before])) touchRounds++;
      if (s.moveIndex > before) {
        const c = s.moves[before];
        if (isExtra(c)) {
          if (firstExtraMove < 0) firstExtraMove = before;
          for (const i of extra) if (models[i].busy && !models[i].isOut && busyWhileMoving.length < 5) busyWhileMoving.push(`${before}:${i}`);
          // Once both are out, the script frees the normal fish that same round.
          const bothOut = extra.every((i) => models[i].isOut);
          for (const i of [small, big]) if (!bothOut && !models[i].busy && mainNotBusy.length < 5) mainNotBusy.push(`${before}:${i}`);
        }
      }
      for (const i of fish) {
        const m = models[i];
        if (!m.isAlive || m.isLost) continue;
        const frame = s.animators.get(i)?.bodySprite.frame.name ?? "";
        const side = m.isLeft ? "left/" : "right/";
        if (!frame.startsWith(side) && wrongSide.length < 5) wrongSide.push(`round ${round} move ${s.moveIndex} fish ${i}: ${frame} facing ${side}`);
      }
    }
    return {
      solved: s.engine.isSolved(), moveIndex: s.moveIndex, total: s.moves.length,
      touchRounds, firstExtraMove, busyWhileMoving, wrongSide, mainNotBusy,
    };
  });

  const failures = [];
  if (!(r.solved && r.moveIndex === r.total)) failures.push(`replay did not solve: ${r.moveIndex}/${r.total}`);
  if (r.firstExtraMove !== 163) failures.push(`first extra-fish move at ${r.firstExtraMove}, expected 163`);
  if (r.touchRounds < 1) failures.push("no blocked push was played before the extra couple's first move");
  if (r.busyWhileMoving.length) failures.push(`extra fish busy while they move: ${r.busyWhileMoving.join(", ")}`);
  if (r.mainNotBusy.length) failures.push(`normal fish not busy during the bonus: ${r.mainNotBusy.join(", ")}`);
  if (r.wrongSide.length) failures.push(`fish drawn facing the wrong side: ${r.wrongSide.join("; ")}`);
  assert(failures.length === 0, failures.join(" | "));

  return { detail: `525 moves solved; ${r.touchRounds} blocked push round(s) before move 163; extra couple unbusy, facing ok` };
}
