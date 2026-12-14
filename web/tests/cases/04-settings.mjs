// Settings wiring: the dialog/voice language setting drives the resolved voice
// directory (cs/nl; en subtitles use the cs voice), the setting round-trips through localStorage, and the
// port's own UI strings + world-map names localize by the setting (docs/038,
// docs/073, docs/090). The Options panel offers cs + en and rebuilds itself in
// the new language when it is switched.

import { gotoWorldmap, assert } from "../lib.mjs";

export const name = "settings: language wiring + UI localization (cs/en/nl)";

export default async function ({ page, baseURL }) {
  await gotoWorldmap(page, baseURL);

  const r = await page.evaluate(async () => {
    const ls = await import("/src/lua/levelScript.ts");
    const ss = await import("/src/storage/settingsStorage.ts");
    const i18n = await import("/src/i18n.ts");
    const wml = await import("/src/lua/worldMapLoader.ts");
    const mapData = window.__game.scene.keys.worldmap.mapData;

    ss.saveSettings({ lang: "nl" });
    const nlDir = ls.levelDialogVoiceDir("airplane");
    const nlSetting = ss.loadSettings().lang;
    const nlTitle = i18n.t("opt_title");
    const nlName = wml.mapName(mapData, "start");

    ss.saveSettings({ lang: "en" });
    const enDir = ls.levelDialogVoiceDir("airplane");
    const enSetting = ss.loadSettings().lang;
    const enTitle = i18n.t("opt_title");
    const enBack = i18n.t("menu_back");
    const enName = wml.mapName(mapData, "start");
    const enSprites = ls.levelSoundSpriteDirs("airplane");

    ss.saveSettings({ lang: "cs" }); // restore default
    const csDir = ls.levelDialogVoiceDir("airplane");
    const csSprites = ls.levelSoundSpriteDirs("airplane");
    const csTitle = i18n.t("opt_title");
    const csName = wml.mapName(mapData, "start");
    const csBack = i18n.t("menu_back"); // reused straight from legacy labels.lua

    return {
      nlDir, nlSetting, csDir, nlTitle, csTitle, nlName, csName, csBack,
      enDir, enSetting, enTitle, enBack, enName, enSprites, csSprites,
    };
  });

  assert(r.nlSetting === "nl", `setting did not persist: ${r.nlSetting}`);
  assert(r.nlDir === "airplane/nl", `nl voice dir = ${r.nlDir}`);
  assert(r.csDir === "airplane/cs", `cs voice dir = ${r.csDir}`);
  // UI strings localize (port label) ...
  assert(r.nlTitle === "Instellingen" && r.csTitle === "Nastavení", `opt_title cs/nl = ${r.csTitle}/${r.nlTitle}`);
  // ... legacy labels.lua reused ...
  assert(r.csBack === "Zpět", `menu_back cs = ${r.csBack}`);
  // ... and world-map names follow the language.
  assert(r.csName && r.nlName && r.csName !== r.nlName, `map name cs/nl = ${r.csName}/${r.nlName}`);

  // English: en subtitles and UI, spoken in Czech (speechLang, docs/090) - the
  // same voice dirs as cs, with the en per-line fallback pools.
  assert(r.enSetting === "en", `en setting did not persist: ${r.enSetting}`);
  assert(r.enDir === "airplane/cs", `en voice dir = ${r.enDir}`);
  assert(r.enSprites.join() === r.csSprites.join() && r.enSprites.includes("airplane/en"),
    `en sprite dirs = ${r.enSprites} (cs: ${r.csSprites})`);
  assert(r.enTitle === "Options" && r.enBack !== r.csBack, `en opt_title/menu_back = ${r.enTitle}/${r.enBack}`);
  assert(r.enName && r.enName !== r.csName, `map name cs/en = ${r.csName}/${r.enName}`);

  // The Options panel: a cs/en language row; switching rebuilds it in English.
  const panel = await page.evaluate(async () => {
    const wm = window.__game.scene.keys.worldmap;
    const texts = () => (wm.optionsOverlay.container?.list ?? [])
      .filter((o) => o.type === "Text").map((o) => o.text);
    wm.optionsOverlay.show();
    const before = texts();
    const en = wm.optionsOverlay.container.list.find((o) => o.type === "Text" && o.text === "English");
    en.emit("pointerdown");
    await new Promise((r) => setTimeout(r, 300));
    const after = texts();
    const lang = (await import("/src/storage/settingsStorage.ts")).loadSettings().lang;
    wm.optionsOverlay.hide();
    (await import("/src/storage/settingsStorage.ts")).saveSettings({ lang: "cs" });
    return { before, after, lang };
  });
  assert(panel.before.includes("Čeština") && panel.before.includes("English") &&
    !panel.before.includes("Nederlands"), `language row = ${panel.before}`);
  assert(panel.before.includes("Nastavení"), `panel title before = ${panel.before}`);
  assert(panel.lang === "en" && panel.after.includes("Options"), `after switch: lang=${panel.lang} texts=${panel.after}`);

  return {
    detail: `voice dir + UI strings (${r.csTitle}/${r.enTitle}/${r.nlTitle}) + map names localize; panel cs/en switch rebuilds`,
  };
}
