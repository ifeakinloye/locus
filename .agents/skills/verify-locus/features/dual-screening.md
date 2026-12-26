# Dual screening

Side-by-side comparison of two independent AI screeners in the right rail (`Both`, Screener 1, Screener 2) with one shared chat thread, a gliding soft-fill lens row, two-finger horizontal swipe navigation, and a fixed-position composer screener pair.

## Sub-features

- `lens-row`: Frameless 36px Row 2 beneath the tabs (`Both`, Screener 1, Screener 2), hidden on Flags, single-screener, and unscreened papers.
- `lens-swipe`: Horizontal two-finger swipe inside Row 2 or the Chat/Criteria scroll area (132px commit, 58px flick, continuous pill position across commit, vertical scroll stays vertical).
- `shared-chat`: Single chat thread with speaker bylines; `Both` shows both screeners' reasons and only differing criteria; individual lenses show that screener's suggestion and checklist.
- `compare-table`: Criteria tab `Both` view with 70px/78px columns, 11px provider marks, tooltips, and expandable both-screener notes.
- `composer-pair`: Fixed-position composer chips that switch who answers next without moving the reading lens; on Mendez offline tutorial papers shows `"Built-in answers"` with no marks, effort, or chevron.
- `tutorial-compare`: Done card quiet button `"Compare two screeners"` opens Mendez and spotlights Row 2 (`CoachTarget::ScreenerRow`); any lens change or leaving Mendez dismisses it.

## How to get to it (user POV)

1. Launch Locus and enter the tutorial project (`Skip` -> `Try tutorial project`).
2. Skip the coach card and open `Mendez et al.` (which ships with two saved screening runs that disagree).
3. Or, after completing the 3-step tutorial, click `Compare two screeners` on the Done card.

## Driving it with verify-locus

Preconditions: fresh sandbox (no `# args:`).

- `$V run dual-screeners` (light) and `$V run dual-screeners --theme dark` (dark).
- `$V run tutorial` verifies the `Compare two screeners` touchpoint and dismiss-on-swipe behavior.

## Gotchas

- Click Row 2 `Both` by coordinates (`938 61` at 1280x820) rather than label when `"Screener 2"` appears multiple times in the rail.
- Headless runs cannot show Liquid Glass translucency, real trackpad feel (`COMMIT_PX`, `FLICK_PX`, `RAIL_AXIS`), or live two-provider model replies.
