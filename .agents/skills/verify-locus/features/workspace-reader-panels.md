# Workspace, reader and panels

The main screen: paper list on the left, PDF with highlights in the middle, Chat / Criteria /
Flags on the right, and a decision pill over the page.

## Sub-features

- `ws-list` paper rows, `Settled` section, search, filter, context menu, drag to pin or settle.
- `ws-reader` PDF pages, highlights, evidence chips, scrolling.
- `ws-find` find in paper.
- `ws-zoom` zoom in, out, reset.
- `ws-tabs` Chat, Criteria, Flags.
- `ws-panels` hide and show each sidebar.
- `ws-widths` layout at 1440, 14-inch (1512x982) and the minimum 960x640.

## How to get to it (user POV)

- Open any project. Click a row, or `J` / `K`.
- `Cmd-1/2/3` or `Tab` for the right panel; `Cmd-\` and `Shift-Cmd-\` for sidebars.
- `Cmd-F`, `Cmd-=`, `Cmd--`, `Cmd-0` in the reader.
- Right-click a row; drag a row up or down.

## Driving it with verify-locus

Preconditions: demo mode, `wait-for "Methods"`.

- **Tour.** `$V run workspace`: tabs, both sidebars, zoom to 115% and back, find "randomized"
  with a match count, next paper, then 1512x982 and 960x640.
- **Theme variants.** `$V run workspace --theme dark`.
- **Context menu.** `right-click "Bauer et al., 2023"`, `expect "Pin to top"`, `key escape`.
- **Hover controls.** `hover "Kowalski et al., 2024"`, `shot`.
- **Drag to pin.** `drag 110 330 110 75` moves the fourth row above the first; the row shows a
  pin.
- **Scroll.** `scroll 650 500 0 -600`.

## Gotchas

- Hidden sidebars are asserted by their footer text (`Analyze all`, `Ask about this paper`).
- Narrow windows drop tab labels to icons and `Find in paper` to a magnifier, so text
  assertions on them fail at 960 wide.
- The top-left is empty headless because the traffic lights are not drawn.
- Text selection, citation clicks, list filter and search: not yet run.
