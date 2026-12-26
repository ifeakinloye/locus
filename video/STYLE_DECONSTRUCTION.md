# Locus launch film: style deconstruction

Format: 1920×1080, 60 fps, 3000 frames (50.0 s). Companion document: [STORYBOARD.md](STORYBOARD.md).

## 0. The idea

**One paper's journey, told with one mark.** A single paper, Lindholm et al., 2024, goes from unread to flagged, verified, and decided by a human. The gesture that carries it is the **evidence highlight**, the amber sweep Locus already draws under a verified quote. It does four jobs:

1. It underlines the headline in the first frame.
2. It lands on the source passage at the emotional peak.
3. It becomes the edge of the Light to Dark wipe.
4. The page it marks folds into the Locus icon.

Two rules follow from the product, not from the references:

- **There is exactly one cursor.** Sheet uses two cursors, human and agent. In Locus only the human acts, so a second cursor would say something false.
- **The selection box is ours.** Sheet draws a Figma box with four square handles. We draw the **Locus bracket**: a hairline box whose bottom-left corner is the heavy L from the app icon.

### What this analysis is based on

| Evidence | Confidence |
| --- | --- |
| Color, layout, and type size, sampled from 800 px keyframes | Measured. Allow ±2 px at 800 px, and small JPEG color shifts |
| Shot order and approximate cut points | Sampled every 2 s (Sheet), 3 s (Lattice), 5 s (PeachSim) |
| Easing, spring feel, stagger | **Inferred** from blur, ghosted words, and half-finished moves in stills |
| Music and sound | **Not available.** The audio plan in this film is original, not a copy |

---

## 1. Reference #1: Sheet (`dipxsyy`, 40 s). Energy

### Shot map

| Time | Picture | Device to take |
| --- | --- | --- |
| 0.25 s | Logo already inside a selection box, two cursors, labels still resolving | **The first frame is a finished poster** |
| 2.25 s | "Design with your coding agent", last words blue, then blue highlight fill | Highlight sweep as the hook |
| 4.25 s | Four cards on an arc at about −14°, −4°, +4°, +13° | Fanned deck, white caption foot |
| 6–8 s | One card grows into the hero, then the app fades in around it | Object continuity between shots |
| 10.25 s | Macro push inside the real UI, size badge pinned to the selection | UI crop bleeds off frame |
| 12.25 s | "Connect" with tool tiles tumbling in, small ones blurred | Provider tiles with depth of field |
| 16.25 s | One prompt card, isolated and huge, over full-bleed art | **Lift one control out of the app and make it the shot** |
| 18–20 s | Vertical wipe with a round handle, full-bleed and then framed | Split wipe |
| 24–26 s | Full-bleed scene with no text | A breath between claims |
| 28–30 s | Canvas goes near-black, code types in | Dark climax |
| 32–36 s | Camera whips across a card row, cards drop into a pocket | Collapse into the logo |
| 38–40 s | Icon, headline, one line, blue pill, platforms | End card that holds still |

### Measured values

- **Canvas:** `#FDFDFD` center falling to `#F2F3F8` in the corners, with a faint dot grid. Middle scenes shift to a cool `#EEF1F8` → `#DBE5F1`.
- **Dark canvas:** `#17202E` at the top center to `#090D16` in the corners. A vignette, never flat black.
- **Accent:** `#2158F0`, used for the selection box, highlight, and call to action. Nothing else is blue.
- **Type:** one grotesque, near-black, tight tracking. Hook ≈ 106 px and shot headings ≈ 94 px at 1080p.
- **Words arrive one at a time.** In four stills the next word is a blurred ghost at roughly 10% opacity, sitting slightly low.
- **Pace:** about 15 scenes in 40 s, or one idea every 2.7 s.

### Leave behind

The two-cursor metaphor, the square Figma handles, the mascot charm, and the cool blue canvas. Locus is a research instrument.

---

## 2. Reference #2: Lattice (`leoliuym`, 81 s). Composure

### The real trick: a fixed aperture

The window card **does not move**. In chapters 1–3 and 5 it sits at the same position and size every time, while the UI inside it zooms from full window to a few lines of text. The eye learns where to look once. That stillness is why an 81-second film feels calm.

| Element | Measured share of frame | At 1920×1080 |
| --- | --- | --- |
| Rail text left edge | 5% | 96 px |
| Aperture left edge | 30.5% | 586 px |
| Aperture right edge | 97% | 1862 px |
| Aperture top and bottom | 12.9% and 87.6% | 139 and 946 px |
| Opening split, window left edge | 46.9%, bleeding off the right | 900 px |

The "26 / 74" rule is therefore a 26% text rail, a gutter of about 4%, and an aperture filling the rest.

### Other grammar

- **Chapter rail:** segmented progress dashes, a tiny `03 / 06` counter, a one-word serif title, and one short sans caption. The caption changes several times per chapter; the title does not. Captions also arrive word by word.
- **Canvas:** warm `#EAE6DD` to `#EBE7DE`. Two or three very large blurred washes drift behind the window: sand `#E7D9BC`, sage `#CBCCBA`, periwinkle `#C8CBD2`.
- **Window:** corner radius ≈ 14 px at 1080p, wide soft shadow, no visible border. Window chrome appears only in wide shots.
- **One layout break:** the "Collaborate" chapter goes two-up. Breaking the grid once makes it an event.
- **Ending:** logo, line, and URL on a bare canvas, held for about 3 s.

### Where Lattice fails on X

Its captions are ≈ 24 px and its counter ≈ 16 px at 1080p. In a phone timeline those are about 4.7 pt and 3.1 pt, which nobody can read. **We keep the layout and nearly double the type.**

---

## 3. Reference #3: PeachSim (`natebirdman`, 68 s). Proof

Take three things:

1. **One number, one shot.** "$0", "6.5 MB", and "9.9s" fill the frame. Our single use is **"0 bytes"**.
2. **Accent marks the winner only.** Everything else is gray. Our version: color belongs to verdicts and evidence.
3. **Rows that build a case.** Receipts and bars add up line by line. Our version: four verdicts land on four beats.

Avoid two things. Its frame at 0.25 s is almost blank, which wastes the thumbnail. Its content sits in a narrow center column, which wastes a 16:9 frame.

---

## 4. The Locus blend

| Decision | From Lattice | From Sheet | Locus result |
| --- | --- | --- | --- |
| Default layout | Rail and fixed aperture | | Same aperture in every chapter |
| Energy | | Springs, isolated controls | Things move **inside** the aperture; the aperture itself stays put |
| Chapter breaks | Dashes, counter, serif word | Whip on the beat | Rail swaps on the beat, aperture holds |
| Peaks | One layout break | Full-bleed scenes | Five full-bleed moments: hook, quote, decision, wipe, end card |
| Cards | | Fan and collapse | Real PDF pages leave the paper list and return to it |
| Ending | Bare canvas | Pill call to action | Dark end card built from the page itself |

**Budget:** about 60% composure and 40% energy. If two shots in a row have an overshooting spring, calm the second one.

---

## 5. Color system

### Film canvas

| Token | Hex | Use |
| --- | --- | --- |
| `paper` | `#F5F3EE` | Lit center of the light canvas |
| `paperEdge` | `#EAE6DD` | Corner falloff. This is Lattice's measured canvas |
| `gallery` | `#FDFCFA` | Highlight behind the headline, S01 only |
| `ink` | `#0A0A0B` | Headlines. 17.8:1 on paper |
| `inkSoft` | `#55524B` | Captions. 7.0:1 on paper |
| `inkFaint` | `#8A867C` | Counter and inactive dashes only. 3.3:1, never for required reading |
| `obsidian` | `#0C0F14` | Dark climax canvas |
| `obsidianLift` | `#182031` | Radial glow behind the dark window and icon |
| `bone` | `#F4F1EA` | Headlines on dark. 17.0:1 |
| `boneSoft` | `#A7ABB3` | Secondary text on dark. 8.3:1 |

Paint the light canvas as `radial-gradient(120% 90% at 62% 42%, #F5F3EE 0%, #F5F3EE 45%, #EAE6DD 100%)`. The falloff matters: Locus's right panel is `#F1F2F3`, so a flat `#F5F3EE` would swallow the window edge.

**Washes.** Two at a time, 900–1200 px wide, 160 px blur, 45% opacity, drifting less than 40 px per chapter. Use amber `#F3E3BC`, sage `#D5E2D3`, and blue `#DBE4F5`. They echo Locus's highlight colors, so the background belongs to the product.

### Brand and meaning

| Role | Light | Dark | Rule |
| --- | --- | --- | --- |
| Locus blue | `#2563EB` | `#3B82F6` | Bracket, pressed keycap, call to action |
| Blue as text | `#1D4ED8` | `#60A5FA` | Page chips |
| Met, Include | `#1D8A56` | `#4ADE80` | Verdicts only |
| Not met, Exclude | `#CF3A3A` | `#F87171` | Verdicts only |
| Unclear, Unsure | `#B46D12` | `#F5B942` | Verdicts only |

These values come from `crates/locus-app/src/theme.rs`. The green, red, and amber text colors are 3.7–4.4:1 on paper, so film-layer verdict words must be at least 44 px and weight 600.

### Highlights

| Highlight | Fill | Meaning in Locus |
| --- | --- | --- |
| **Active evidence** | `rgba(255,196,32,.62)`, shows as `#FFDA75` on white | The quote being read. **The film's motif** |
| Other evidence | `rgba(253,230,138,.26)` | Cited, not active |
| Positive flag | `rgba(167,243,208,.50)` | Keyword such as "RCT" |
| Neutral flag | `rgba(191,219,254,.52)` | Keyword such as "Outpatient" |
| Negative flag | `rgba(254,202,202,.54)` | Keyword such as "Adult cohort" |

Never use amber as decoration. It appears on the headline, on verified quotes, and nowhere else in the film layer.

### Real app surfaces, for matching

| Surface | Light | Dark |
| --- | --- | --- |
| Sidebar | `#ECEDEF` | `#151617` |
| PDF stage | `#F8F8F9` | `#0C0C0D` |
| Right panel | `#F1F2F3` | `#121213` |

The PDF page **stays white in Dark mode**. The wipe therefore ends on a glowing white page with an amber line in a black room. Compose for that.

---

## 6. Typography

| Role | Face | Size / line | Tracking | Weight |
| --- | --- | --- | --- | --- |
| Hook | Newsreader Display | 132 / 140 | −0.025em | 500 |
| Giant number | Newsreader Display | 300 / 300 | −0.03em | 500 |
| Chapter title | Newsreader Display | 104 / 108 | −0.02em | 500 |
| Full-bleed statement | Newsreader Display | 68 / 76 | −0.015em | 500 |
| End wordmark | Newsreader Display | 160 / 160 | −0.03em | 500 |
| Rail caption | Inter | 44 / 54 | −0.01em | 500 |
| Tag, call to action | Inter | 40–44 / 52 | −0.01em | 600 |
| Card label, qualifier | Inter | 32 / 42 | 0 | 500 |
| Counter `01 / 04` | Inter, tabular figures | 28 / 32 | 0.04em | 500 |
| Keycap | Inter | 56 | 0 | 600 |

- **Why Newsreader and not Instrument Serif.** The scaffold loads Instrument Serif, which has one weight and hairline strokes that break up under X's compression. Newsreader has a Medium weight and a display optical size, and it looks like a journal. It is in `@remotion/google-fonts`. If you do not want to change `fonts.ts`, Instrument Serif is an acceptable fallback at 118% of these sizes.
- **Use Inter in the film layer, not SF Pro.** SF belongs inside the captured app. Keeping them apart also tells viewers which text is ours and which is the product's.
- **Serif makes claims, sans gives details.** Never mix them within one line.
- Sentence case. No exclamation marks. Captions run to 38 characters and three lines at most.
- Every line of copy was measured in the real fonts at these sizes and fits.

### Phone legibility

A phone timeline shows the film about 375 pt wide, so **5.1 film px = 1 pt**.

| Film size | On a phone | Verdict |
| --- | --- | --- |
| 104 px and up | 20 pt | Headline |
| 44 px | 8.6 pt | Smallest caption |
| 36 px | 7.0 pt | **Floor for any UI text the viewer must read** |
| 32 px | 6.3 pt | Labels and qualifiers only |
| 25 px (native 2× capture) | 4.9 pt | Texture. Never rely on it |

- In a wide window shot, 13 pt UI text is 12 px. Wide shots are for atmosphere and must not carry a claim.
- The film must work **muted**. Each claim is on screen as words or as an obvious action.
- Keep required text inside x 80–1840 and y 60–980. X covers the lower corners with its timer and mute button.
- Allow at least 0.25 s per word, plus 0.4 s.

---

## 7. Layout

```
 80        464 520                                              1856 1920
  |   rail   |  |                  aperture                       |   |
  | — — — —  |  |  1336 × 836, radius 18                          |   |  y 122
  | 02 / 04  |  |  content zooms inside; the frame never moves    |   |
  | Verify   |  |                                                 |   |  center y 540
  | caption  |  |                                                 |   |
  |          |  |                                                 |   |  y 958
```

| Item | Value |
| --- | --- |
| Rail | x 80, width 384, block centered on y 540 |
| Dashes | Four, 44×4 px, 10 px gap, radius 2. The active one fills with chapter progress |
| Aperture | x 520, y 122, 1336×836. Same 16:10 ratio as the captures |
| Resting window zoom | 0.464 of the 2880×1800 plate |
| Window shadow | `SHADOWS.windowFloating` when moving, `windowResting` when still |
| Traffic lights | Draw them at (14, 14) pt. The offscreen renderer leaves that corner empty. Wide shots only |

**Five full-bleed breaks:** S01 hook, S09 quote, S11 decision, S18 wipe, S19–S20 ending. Nothing else leaves the aperture.

### The Locus bracket

- Box: 3 px Locus blue, radius 10, 22 px of padding around the text.
- Bottom-left corner: an L with 56 px arms, 12 px thick, rounded like the icon.
- Entry: scale 1.05 → 1 on `SPRING_BRACKET`, snapping exactly on a beat.
- It marks **what to look at**, once per chapter at most.

### Lifted controls

From Sheet's prompt card. Crop one real control out of a capture, such as the decision bar, set it large at the center, and drop the workspace behind it to 28 px blur and 55% opacity. Crop only; never redraw or relabel it.

---

## 8. Motion

### Spring table

Remotion `spring()` at 60 fps. "90%" and "99%" are the frames needed to get there, computed from the physics. The first five presets already exist in `src/lib/motion.ts`; add the rest there.

| Preset | stiffness | damping | mass | Overshoot | 90% | 99% | Use |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `SPRING_SNAPPY` | 260 | 22 | 0.7 | 1.2% | 9 | 19 | Tags, chips, call to action |
| `SPRING_EDITORIAL` | 130 | 24 | 1.0 | 0 | 22 | 39 | Titles, words |
| `SPRING_CAMERA` | 90 | 24 | 1.2 | 0 | 32 | 61 | Pan and zoom inside the aperture |
| `SPRING_WIPE` | 210 | 32 | 0.9 | 0 | 19 | 35 | Masks, clamped |
| `SPRING_CARD` | 170 | 18 | 0.85 | 2.9% | 12 | 28 | Single cards |
| `SPRING_LOCUS_UI` | 420 | 36 | 1.0 | 0.3% | 10 | 15 | Any UI we animate ourselves |
| `SPRING_WINDOW_3D` | 92 | 17 | 1.1 | 0.7% | 21 | 29 | Hero window settle |
| `SPRING_FAN` | 210 | 20 | 0.9 | 3.6% | 11 | 26 | Card fan out |
| `SPRING_COLLAPSE` | 240 | 29 | 1.0 | 0 | 14 | 22 | Cards returning to the window |
| `SPRING_BRACKET` | 520 | 30 | 0.8 | 3.3% | 6 | 16 | Bracket and keycap |
| `SPRING_BADGE` | 230 | 18 | 0.8 | 6.1% | 9 | 23 | Provider tiles. The bounciest thing in the film |
| `SPRING_VERDICT` | 420 | 28 | 0.8 | 2.4% | 7 | 18 | Verdict rows |
| `SPRING_HIGHLIGHT` | 120 | 24 | 1.0 | 0 | 24 | 44 | Amber sweep, clamped |
| `SPRING_THEME_A` | 64 | 17 | 1.1 | 0 | 31 | 54 | Wipe, first leg |
| `SPRING_THEME_B` | 52 | 16 | 1.2 | 0 | 36 | 63 | Wipe, second leg |
| `SPRING_PULLBACK` | 46 | 14 | 1.1 | 0 | 35 | 60 | Final 3D ease |
| `SPRING_EXIT` | 320 | 38 | 1.0 | 0 | 14 | 26 | Everything leaving |

`SPRING_LOCUS_UI` is the shipping value for the decision bar in `crates/locus-app/src/island.rs`. Film-layer UI moves exactly like the app.

### Rules

1. **No linear easing** for anything a viewer sees start or stop. Constant drift is allowed for washes, and for camera creep under 2% per second.
2. **To land on a beat, start early.** Start = beat frame − the 90% column. A verdict that lands on f1080 starts on f1073.
3. **Exits are faster than entrances.** Aim for 10–14 frames, always overlapped by the next entrance.
4. **Words:** 5 frames apart, rising 18 px, blur 10 → 0 px, opacity 0 → 1, on `SPRING_EDITORIAL`. Never animate single letters.
5. **3D:** perspective 2400. Up to 14° on entry and 0° at rest. Never leave UI tilted while someone needs to read it.
6. **Paper flips are hard cuts.** One frame, no slide. The app switches instantly, so an added transition would undersell it.
7. **Motion blur** only on whips, tiles, and the page 1 → 2 rush. Use 6–8 samples and never blur UI at rest.
8. **Plates scale to 1.5× at most.** For larger paper text, zoom **in the app** and recapture, because the PDF renders again at full sharpness.
9. **Film grain** 3%, static. The dark plate also carries Locus's own grain.

---

## 9. Rhythm and sound

**120 BPM.** One beat is exactly 30 frames and one bar is 120. Every chapter boundary in the brief falls on a beat: f330 is beat 11, f960 beat 32, f1800 beat 60, f2520 beat 84, and f3000 beat 100.

| Section | Shots | Average shot | Feel |
| --- | --- | --- | --- |
| Hook, 0–5.5 s | 2 | 2.8 s | Confident, immediate |
| Read, 5.5–16 s | 4 | 2.6 s | Quick, light |
| Verify, 16–30 s | 5 | 2.8 s | Slows down. The quote gets 4 s |
| Control, 30–42 s | 5 | 2.4 s | Fastest section |
| Native, 42–50 s | 4 | 2.0 s | One long gesture, then stillness |

- Cuts fall on beats. UI events may fall on half beats (15 frames) but no finer.
- **Remove the music for one beat before the first verdict**, f1050–1080. The gap does more than a riser would.
- **Palette:** felt-piano pulse, soft low kick, brushed noise hat, warm pad, and one glassy chime reserved for verified quotes. Real-world sources: paper, mechanical key, pencil, card stock.
- **Avoid:** trailer hits, dubstep wobble, typing loops, applause, and generic whooshes on every cut.
- **Levels:** −14 LUFS integrated, −1 dBTP peak, effects 6–9 dB under music. Music must be original or licensed for commercial social use.

The full cue list is in [STORYBOARD.md](STORYBOARD.md#6-audio-and-sfx-cue-sheet).

---

## 10. Honesty rules

These are creative constraints. Researchers will be the harshest viewers, and one false claim ends the thread.

| Say | Never say | Why |
| --- | --- | --- |
| "Two AIs. One human decides." | "Dual screening", "second reviewer" | `METHODS.md`: AI never replaces an independent second human reviewer |
| "Suggestion: Exclude" | "Excluded by AI" | The human records every decision |
| "Every quote checked against the PDF." | "Never wrong", "no hallucinations" | A real quote can still support a wrong verdict |
| "0 bytes of your papers leave your Mac", with a local model | "Fully private", "nothing is ever sent" | Cloud providers do receive the text, and models download once |
| "Covidence notes. PRISMA 2020 counts." | "Syncs with Covidence" | Locus copies notes and exports files |
| "Built in Rust. No Electron." | A frame rate or "zero lag" figure | No benchmark supports a number |

- Name providers only to show compatibility. Never imply a partnership.
- All papers are invented sample data. The film uses no real library, account, or key.
- Any rebuilt UI is labeled "Sample values". This film has one such element, the limits card.
- S08 carries the line "Sample project. Run time shortened."
