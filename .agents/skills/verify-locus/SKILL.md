---
name: verify-locus
description: Verify the Locus desktop app (native macOS, Rust + GPUI) by driving it headlessly, with real keys and clicks, and capturing screenshots. Use after changing anything a user sees or does (onboarding, Settings, Light/Dark, grain, the reader, sidebars, shortcuts, decisions, projects, import), or when asked to screenshot, prove or visually check Locus.
---

# Verify Locus

`verify-locus` runs the real app in an **offscreen** GPUI window with the Metal renderer.
Nothing appears on the display, focus is never taken, a running Locus is not touched, and no
macOS permission is needed. A **flow** file sends keystrokes and mouse events, finds controls
by their on-screen text (Vision OCR) and writes 2x PNGs.

Run from the repo root. `V=.agents/skills/verify-locus/verify-locus`

## Quick start: Onboarding, Settings, main workspace

```sh
$V run onboarding                      # 4 steps on an empty library
$V cleanup s1                          # `settings` needs a fresh library
$V run settings settings-persisted --sandbox s1   # 4 pages, dark, grain, glass, then restart
$V run workspace                       # panels, zoom, find, 1440 / 14-inch / minimum width
$V cleanup
```

Every run prints `evidence: <dir>`. **Open the PNGs with Read**: a PASS means the steps and
text assertions held, not that the screen looks right.

Other flows: `smoke`, `tutorial` (the guided path), `tutorial-return` (swipe back, off-topic
question, hidden notes), `hotkeys` (decisions and shortcuts), `import` (new project, PDF drop),
`settings-escape` (known failure, see [settings](features/settings-appearance.md)).
Feature recipes are in [`features/`](features/README.md); read the matching one first.

## Launch

There is no server to keep running. Each flow starts its own app process and it exits.

```sh
$V build      # optional; `run` builds anyway
```

- The first build compiles GPUI (a few minutes); later ones take seconds. Output is under
  `target/verify-locus/`, apart from your own `target/debug` and `target/release`.
- It compiles the **working tree** of `crates/`, so it tests your uncommitted change.
- Ready: the flow's first `wait-for` passes. Start every flow with one.
- Each run gets a sandbox with its own `HOME`, `TMPDIR` and database, a bare `PATH` and no
  `OPENROUTER_API_KEY`. The real library, keychain items and provider sign-ins are unused.
- With no `--demo` or `--db` in the flow, the run uses an empty sandbox database: first launch,
  real persistence.
- Teardown is automatic: the sandbox is deleted after the run unless `--sandbox NAME` or
  `--keep`. `--sandbox` is shared by every flow in that command, so never give it to two
  first-run flows. A hung run is killed after `--timeout` seconds (240).

## Doctor

```sh
$V doctor
```

Checks the tools, warns if the built driver is older than the sources, then renders the demo
workspace and reads it back. Run it first whenever something looks off.

## Drive

```sh
$V run FLOW [FLOW...] [--size 1512x982] [--theme light|dark] [--out DIR] [--sandbox NAME] [--no-build] [-- APP_ARGS]
```

`FLOW` is a name in `flows/` or a path. Put one-off flows in your scratch directory. A flow's
`# args:` line sets app options (`--demo`, `--no-onboarding`, `--onboarding`, `--tab chat`,
`--modal settings`, `--theme dark`) and `# size:` sets the window in points.

| Step | Effect |
|---|---|
| `wait-for "Text" [secs]` | Poll until on screen (default 20s). For anything async |
| `expect "Text"` / `expect-not "Text"` | Assert it is / is not anywhere on screen |
| `click "Text" [n]` | Click a label; `n` picks among several. Add `+cmd` or `+shift` |
| `click "Label" x=N` | Label's height, at x=N: the slider or switch on that row |
| `capture-click "Label" PREFIX N` | Click and save N frames at 16 ms intervals as `PREFIX-000.png` onward. Uses the test clock, so this checks motion and color, not display frame rate. |
| `click X Y` | Click a point. Also `double-click`, `right-click`, `hover` (text or point) |
| `key cmd-, escape j` | GPUI keystrokes: `cmd-shift-z`, `cmd-\`, `enter`, `tab`, `?` |
| `type "text"` | Type into the focused field |
| `drag X1 Y1 X2 Y2` | Press, move, release |
| `scroll X Y DX DY` | Trackpad scroll at a point; negative DY moves down the page |
| `drop X Y /path.pdf` | Drop files onto the window. `{skill}` means this directory |
| `resize W H` | Resize mid-run |
| `shot NAME` | Save `NAME.png`; fails if blank |
| `text` | Print every OCR line with its point. Use it to find labels and coordinates |
| `sleep MS` / `frames N` | Let time or animation pass |

Label rules: whole words, any case. A whole line beats a same-case match, which beats any
match. Capital `I` and `l` are treated as one letter. An ambiguous label fails and lists the
matches. Coordinates are points: a pixel position in a PNG divided by 2. Prefer labels; for a
switch or slider use `"Row label" x=N`, which holds when rows are added above it. Use two
numbers only for icons.

## Evidence

Default: `target/verify-locus/evidence/<time>-<flow>-<pid>/` with the PNGs, `transcript.log`,
`flow.txt`, `meta.json` (git head and a hash of the `crates/` diff) and, for database runs,
`library.txt` (saved settings, prefs, projects, decisions, read after exit).
`cargo clean` deletes it; pass `--out DIR` for anything that must last.

- Drive what a user would: keys, clicks, drops. Never set app state from code.
- Shoot before and after the action under test.
- Prove a saved change twice: on screen and in `library.txt`, or after a restart with the same
  `--sandbox`.
- Say what headless cannot show (below) instead of implying it was checked.

## Cleanup

```sh
$V cleanup          # every kept sandbox this tool made
$V cleanup s1       # one
```

It removes sandboxes only. Evidence and build output stay. Nothing is killed by name.

## What headless cannot prove

| Not covered | Why |
|---|---|
| Liquid Glass see-through and blur | The offscreen renderer clears to opaque. Only the setting and the glass rows are verifiable |
| Traffic lights, title bar, window shadow, real minimum size | No macOS window. Keep the top-left clear by eye |
| File and folder pickers (Add papers, Upload font) | The click does nothing. Use `drop` for PDFs |
| Following the macOS System appearance | System renders as Light. Use `--theme dark` or click Dark |
| Menu bar, app activation, dictation, IME, frame pacing | Platform features |

For those, a live window is needed: build `cargo build -p locus-app --release`, then refresh the
executable in `build/Locus.app` and run `scripts/open-fresh-macos.sh` for interactive onboarding.
Keep the real macOS `HOME` for live sign-in. A temporary home hides the default login keychain.
The launcher isolates the database and Claude and Codex config directories. System credentials
can still be shared. Keep the headless harness isolated as usual. Find **your** pid's window with
`cua-driver list_windows '{"pid":N}'`, and capture it with `screencapture -x -o -l <window_id>`
(needs Screen Recording; input through cua-driver also needs Accessibility). Ask the user before
doing this: it opens a window on their desktop, their own clicks can change its state, and a
tiling window manager (OmniWM) may move it and refuse resizes. Kill only the pid you started.
Live input and resizing have not been proven by this skill.

## Gotchas

- **Build fails in `crates/`**: the tree may be mid-edit, possibly by another agent. Retry, or
  `--no-build` to use the last good driver, and say that the evidence is from that older build.
- A drop right after keyboard input is ignored: `hover X Y` first.
- OCR also reads the PDF. `expect` and `click` can match paper text; use a more specific label.
- OCR misses icons and very faint text. Text ending in `…` is matched without the dots.
- Do not press `a`, click `Analyze` or send chat in a database run: it starts real provider
  calls (signed out in the sandbox, so they fail). Demo chat is scripted and safe.
- Never save an API key in a flow. There is no sandbox keychain.
- The harness includes `crates/locus-app/src` modules by path and reads `main.rs` for the list.
  If `main.rs` gains items other than `mod` and `main`, or `LocusApp::new`, `Session::open` or
  `CliConfig::parse` change shape, update `verify-locus` or `harness/driver.rs`.
