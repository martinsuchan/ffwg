# 090 - English: English subtitles with the Czech voice

2026-12-14

The game could only be played in Czech. The Options panel now offers **Čeština /
English**. The language row had been hidden since docs/075, when Dutch was the only
other choice.

## What was done

- **What the data has.** Every level, every demo/poster and the shared joke pools
  have English subtitles (`dialogs_en.lua`, `*_dialogs_en.lua`), and `labels.lua`
  has the English UI. English *voice* is a different story. `legacy/sound/*/en`
  exists for 31 levels, but only linux is voiced (62 of 63 clips). The other 30 hold
  songs and effects: viking1's band, cancan's piano, a few lines. The shared pools
  have no `en` audio at all. An English game with English voice would be silent
  almost everywhere.
- **The original kept text and voice apart.** It has options `lang` and `speech`
  (`Application.cpp`; `ResDialogPack::findDialogSpeech` looks the clip up in
  `speech`, falling back to `en`), and English players usually picked Czech speech.
  The port has no speech selector, so English text simply gets the Czech voice:
  `speechLang()` in `settingsStorage.ts` maps `en → cs` (cs and nl map to
  themselves).
- **Text language vs speech language in the loaders.**
  - Dialog *files* use the text language.
  - Every *sound* path uses the speech language: the `currentSoundPrefix`es,
    `levelSoundSpriteDirs`, `levelDialogVoiceDir`, the sound durations, and in
    `demoScript.ts` the movie's/poster's prefix.
  - The per-line en voice fallback (docs/060) still applies, so en-only clips
    (viking1's band) keep playing.
  - `options_getParam("speech")` now returns the speech language;
    `options_getParam("lang")` returns the text one (the briefcase demo picks its
    pictures by it).
  - In English the en fallback dialog file (docs/036) is not fetched a second
    time.
- **Options panel.**
  - `SHOW_LANGUAGE = true`, and `LANGS` lists cs + en; nl stays built but not
    offered.
  - Clicking a language rebuilds the panel, so its own labels switch at once.
    The rebuild is deferred one tick, because `hide()` destroys the clicked
    button.
  - Dialogs switch from the next level loaded, as before (docs/038).
- **Package size:** unchanged. The en clips were already shipped for the
  fallback, and English needs no new audio.

Verified:
- `tsc -b` passes.
- e2e `04-settings` was extended: the en voice dir is `airplane/cs`, the en
  sprite dirs equal the cs ones, the en strings and map names are checked, and the
  panel offers cs + en (no nl) and rebuilds as "Options" after clicking English.
- A scratch sweep with `lang=en` passed:
  - e2e 05 (all 81 levels load, tick and bind every host function);
  - all 10 posters and the briefcase demo load;
  - duckie: 104 dialogs, English subtitles, all voiced from cs;
  - viking1: 112 lines voiced from cs, plus 8 band clips from en.
- Screenshots: the panel in both languages, and viking1 with "This must be a
  Viking ship!".
- Full suite 15/15.

## Open for next time

- No separate speech selector (e.g. English text + English voice for linux, or nl
  voice): the original's `speech` option. Cheap to add as another row if wanted.
- English text is wider than Czech in places; nothing overflowed in the checked
  panels, but long subtitles on narrow rooms are the usual risk (docs/026).
