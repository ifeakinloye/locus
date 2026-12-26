# Locus verification map

The maintained source for checking what a user can see and do in Locus. Read this index, then the
matching feature file. Command reference: [`../SKILL.md`](../SKILL.md).

## Baseline preconditions

- Run from the repo root on macOS. `V=.agents/skills/verify-locus/verify-locus`.
- `$V doctor` passes.
- Each flow gets its own sandbox. Nothing needs seeding by hand:
  - **Demo** (`# args: --demo --no-onboarding`): two sample projects, in memory, scripted chat.
  - **Database** (no args): empty library, so onboarding opens. `click "Skip"` then
    `click "Try tutorial project"` gives a saved tutorial project.

## Driving conventions

- Start every flow with `wait-for`. After opening the tutorial project, `wait-for "Abstract"` so
  the PDF has drawn.
- Click by label. Use points only where there is no text, and follow the click with an `expect`
  that would fail had it missed.
- Points below assume a 1440x900 window.
- One behavior per `shot`, numbered in order.

## Proof and skip reporting

- Look at the PNGs. A passing flow does not judge layout, color or clipping.
- A saved change needs `library.txt` or a restart, not only the screen.
- Name the feature, sub-feature IDs and entry point each artifact covers.
- "Not yet run" in a file means the recipe is written from the source and unproven. Report a
  sub-feature you did not drive as not verified, even if a neighbor passed.

## Feature entry contract

An H1, one paragraph, then `Sub-features`, `How to get to it (user POV)`,
`Driving it with verify-locus` (starting with `Preconditions:`), and `Gotchas`.

## Features

- [Onboarding](./onboarding.md): first run, the four steps, replay.
- [Settings and appearance](./settings-appearance.md): General, Appearance, Providers, theme,
  grain, Liquid Glass, persistence.
- [Workspace, reader and panels](./workspace-reader-panels.md): paper list, PDF, find, zoom,
  right panel, widths.
- [Hotkeys, commands and decisions](./hotkeys-commands.md): keyboard review, undo, the decision
  island, the Hotkeys page.
- [Projects and import](./projects-import.md): project switcher, new project, PDF drop.
- [Dual screening](./dual-screening.md): Row 2 lens bar, two-finger lens swipe, shared chat, comparison table, tutorial Compare touchpoint.

Not yet mapped: analysis and provider runs, chat, protocol and criteria editing, flags editing,
calibration, export and share, Covidence, dictation, multi-select bulk actions.
