# Hotkeys, commands and decisions

Screening runs from the keyboard. `crates/locus-app/src/commands.rs` lists every command and
shortcut, and the Settings Hotkeys page is drawn from it. Read it before testing a shortcut.

## Sub-features

- `keys-decide` `I`, `E`, `U` record a decision and move on; `D` opens the decision island.
- `keys-undo` `Cmd-Z`, `Shift-Cmd-Z`.
- `keys-paper` `J`/`K` move, `S` settle, `P` pin, `N` note.
- `keys-help` `?` or `Cmd-/` opens the Hotkeys page.
- `keys-hotkeys-page` groups and lists every command.
- `keys-app` `Cmd-K`, `Cmd-N`, `Cmd-,`, `T` toggles theme, `Escape` closes the top layer.
- `keys-typing` plain letters type into a focused field instead of acting.

## How to get to it (user POV)

- Press the key with no text field focused.
- Settings, `Hotkeys`.
- Click `Decide` on the pill, then a choice.

## Driving it with verify-locus

Preconditions: database mode, tutorial project open, so decisions can be read back.

- **Keyboard review.** `$V run hotkeys`: include, undo, exclude, island, `?`, Hotkeys, `Cmd-K`,
  `Cmd-N`, theme toggle. `library.txt` shows `Ritter et al., 2024 | exclude | 1`.
- **One decision.** `key i`, `wait-for "BRIDGE"`; the settled count rises by one.
- **Island by mouse.** `click "Decide"`, then `click "Include"`: not yet run.
- **Typing guard.** `click "Ask about this paper"`, `type "ie"`, then check `library.txt` has
  no new decision: not yet run.

## Gotchas

- `key` uses GPUI names: `cmd-/`, `?`, `cmd-shift-s`, `cmd-backspace`.
- Shortcuts do nothing while a dialog or onboarding is open.
- A decided paper leaves for `Settled`, so row positions shift after each one.
- `a` starts a real analysis. Do not press it.
- `Cmd-O` opens a native picker and does nothing here.
