# Onboarding

A full-window introduction shown on first run: Welcome, How Locus works, Choose an appearance,
Connect an AI provider, Choose a folder for Locus, Start screening. Choices apply at once and
are saved.

## Sub-features

- `onboard-first-run` opens by itself on an empty library.
- `onboard-steps` moves with the primary button, `Enter` and `Back`.
- `onboard-tour` loops through Criteria, Flags, Evidence and Decide with Gaussian blur handoffs
  and clickable scene pills.
- `onboard-appearance` sets mode, surface color, grain and font.
- `onboard-providers` shows sign-in status, with `Set up later`.
- `onboard-folder` picks or creates the Locus library folder, or skips with `Set up later`.
- `onboard-finish` creates a project or opens the tutorial, and does not return.
- `onboard-skip` leaves by `Skip` or `Escape`.
- `onboard-replay` runs five steps from Settings and ends with `Done` on the folder step.

## How to get to it (user POV)

- Launch with an empty library.
- Launch with `--demo` (opens unless `--no-onboarding`) or `--onboarding`.
- Settings, General, `Replay onboarding`.

## Driving it with verify-locus

Preconditions: database mode for first-run and persistence.

- **All steps.** `$V run onboarding`. Shots `01-welcome` to `11-tutorial-project`; `library.txt`
  has `"themeMode":"dark"`, `"grain":40` and `onboarding_done | 1`.
- **Advance and go back.** `click "Get started"`, `click "Continue"`, `key enter`,
  `click "Back"`; each is followed by `expect` of that step's title.
- **Skip.** `click "Skip"` leads to `expect "Try tutorial project"`. `key escape` does the same.
- **Replay.** In a demo flow: `key cmd-,`, `click "Replay onboarding"`,
  `wait-for "Welcome to Locus"`, `click "Get started"`, `click "Continue"`, `click "Done"`,
  then `expect-not "Connect an AI provider"`.
- **Does not return.** `$V run onboarding --sandbox ob`, then a second flow with the same
  `--sandbox` that does `expect-not "Welcome to Locus"`. (Proven by `settings-persisted`.)

## Gotchas

- `Dark` also appears in the subtitle; the same-case rule picks the segment.
- OpenRouter reads "API key needed" in the sandbox whatever the user's real accounts are.
  Claude and Codex status depends on which CLIs the bare `PATH` can reach; do not assert it.
- Grain is a continuous slider: `click "Grain" x=840` gives 40% at 1440x900.
- Do not type an OpenRouter key.
- `Enter` advances; on the last step it finishes onboarding.
- Font list, `Upload…`, surface swatches: not yet run. Swatches have no text: use points.
