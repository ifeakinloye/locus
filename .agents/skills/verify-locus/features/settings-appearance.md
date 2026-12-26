# Settings and appearance

A two-pane dialog with General, Appearance, Providers and Hotkeys. Changes apply and save as
they are made; there is no Save button.

## Sub-features

- `settings-open` opens by shortcut or the gear.
- `settings-general` tooltips, animations, right panel default, paper rows, OCR, images, replay.
- `settings-mode` System, Light, Dark.
- `settings-color` surface and accent swatches and hex fields.
- `settings-grain` grain slider and `Reset`.
- `settings-glass` Liquid Glass switch and translucency.
- `settings-font` app font and font file upload.
- `settings-providers` primary and second screener, reasoning, concurrency, accounts, limits.
- `settings-search` finds a setting by name.
- `settings-restore` restores the page's defaults.
- `settings-persist` survives a restart.

## How to get to it (user POV)

- `Cmd-,`.
- The gear at the bottom left of the sidebar.
- Launch with `--modal settings`.

## Driving it with verify-locus

Preconditions: database mode for persistence; demo mode is enough for looks.

- **Pages and look.** `$V run settings`. Shots `01` to `08`: General, Appearance light and dark,
  grain, glass, Providers, Hotkeys, then the workspace.
- **Persist.** `$V run settings settings-persisted --sandbox s1`. `library.txt` has
  `"themeMode":"dark"`, `"glass":true`, `"grain":50`, and the second flow finds the glass rows.
- **Mode.** `click "Dark"`, `click "Light"`, `click "System"` on Appearance.
- **Grain.** `click "Grain" x=985`, then `expect "50%"`.
- **Liquid Glass.** `click "Liquid Glass background" x=1097`, then `expect "Glass translucency"`.
- **Close.** `click "Done"` or `key escape`, then `expect-not "Search settings"`.
- **Escape after a slider.** `$V run settings-escape`.
- **Search.** `click "Search settings"`, `type "grain"`, `expect "Grain"`.
- **Narrow check.** `$V run settings --size 960x640`: not yet run, and the points above move.

## Gotchas

- Glass cannot be seen headless (no blur, opaque capture). Verify the switch and saved value,
  and say the look is unverified.
- System mode always renders light here.
- The `x=` values hold at 1440x900 only. Take new ones from a screenshot at other sizes.
- **Known bug (seen 2026-12-23):** after clicking the Grain slider and switching to another
  page, `Escape` no longer closes Settings. Escape right after the click, or without using the
  slider, works. Likely cause, not confirmed: the slider holds keyboard focus after its page is
  removed. `settings-escape` fails until this is fixed; delete this note when it passes.
- Grain covers the app surfaces; the PDF page stayed clean at 50% on 2026-12-23. Compare both
  the chrome and the page at 0% and at the value under test.
- Accent, surface, hex fields, font menu, Restore defaults, General toggles and Provider
  controls: not yet run. Upload font needs a native picker and cannot be driven.
