# Projects and import

A review is a project. The switcher at the top of the sidebar changes and creates them; PDFs
are added by dropping them on the window or choosing files.

## Sub-features

- `project-switch` switcher menu and next / previous project.
- `project-new` name and optional protocol.
- `project-empty` empty states with `Import PDFs` and `Add criteria`.
- `import-drop` drop PDFs on the window.
- `import-pick` choose files or a folder.

## How to get to it (user POV)

- Click the project name, or `Cmd-K`.
- `Cmd-N`, or `New project` in the switcher.
- Drop PDFs on the window, `Add papers`, or `Cmd-O`.
- `Shift-Cmd-]` / `Shift-Cmd-[` to cycle.

## Driving it with verify-locus

Preconditions: database mode.

- **Create and import.** `$V run import`: switcher, `Cmd-N`, type a name, `Enter`, then drop
  `flows/fixtures/verify_import.pdf`. `library.txt` lists `Verification review` and
  `verify import`.
- **Your own PDF.** `hover 700 450` then `drop 700 450 /abs/path.pdf`. The title is the file
  name with `_` as spaces.
- **Cycle.** Demo mode has two projects: `key cmd-shift-]`: not yet run.

## Gotchas

- A drop straight after typing or a shortcut is ignored until the pointer moves. Keep the
  `hover`. Not checked whether a Finder drag on a live window behaves the same.
- The one-line fixture is reported as a scanned PDF. That is expected for so little text.
- `import-pick` uses a native picker and cannot be driven headless.
- Rename and delete project: not yet run.
