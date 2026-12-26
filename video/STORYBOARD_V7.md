# Locus launch film: storyboard v7

**48.0 s, 2880 frames, 60 fps, 1920×1080.** Replaces the v6 film. Frame ranges include the first number and exclude the second. All frames are global.

Every 3D pose marked ✔ was rendered against the real plates in headless Chrome while writing this plan. Plate coordinates were measured from pixels, not estimated. The `motion.ts` code in section 5 compiles under this repo's strict `tsconfig`.

## 0. Read first: five corrections to the brief

I checked the brief's claims against the app source and the plates. These change what goes on screen.

| Brief says | What is true | v7 does |
| --- | --- | --- |
| Import from "RIS / PubMed" | The importer reads **Covidence CSV, Rayyan CSV and RIS** (`import_covidence.rs`; the button says exactly that). There is no PubMed file import. PubMed is only an optional metadata lookup | Says "Covidence, Rayyan, RIS or a folder". **Never says PubMed** |
| "No hallucinations" | Locus rejects quotes that are not in the PDF text. METHODS.md also says a real quote can sit under a wrong verdict | Shows the exact quote. Never claims the AI is right |
| P14 shows the two AIs | P14 comes from the tutorial project and labels them **"Screener 1 / Screener 2"**, which reads as two human screeners. Normal projects show the model names, or "AI 1 / AI 2" | Relabels to "AI 1 / AI 2" from the first visible frame (section 3, B5). A recapture is better |
| P14 and P16 are both "Mendez" | They are two different synthetic papers with different titles | P14's page and title never appear, only its verdict text |
| "0 bytes" | True for papers screened with a local model. The model itself downloads once | Keeps that qualifier on screen |

Also: Homebrew `ffmpeg` is broken on this machine (missing `libx265.216.dylib`). Use `npx remotion ffmpeg`.

---

## 1. Creative thesis

**Follow one document.** The blue page inside the Locus icon lifts out, becomes the headline's highlight, becomes a deck of import files, becomes a real paper, gets judged and quoted, and finally slides back into the icon. The film is one object changing form for 48 seconds.

This works because of the icon itself: **its L is a pocket.** Papers slot in behind it exactly where the blue page sits ✔. Sheet needed a backpack for this ending. Locus already has one.

Three rules follow:

1. **No viewport tours.** The full app window appears twice, both times as a step in a move. It never holds as the subject. When the app is on screen, the camera is on one specific thing.
2. **One feature per beat, and the picture proves the words.** If the sound is off and the headline is covered, a reviewer should still understand what happened.
3. **Color means something.** Blue is Locus and the user's action. **Amber appears only when a quote is found**, first at f1440. Red and green are verdicts.

### What we take from Sheet

| Sheet moment | What it really does | Locus version |
| --- | --- | --- |
| 0:00–0:03.3 | Logo becomes the value line | The icon's page becomes the highlight behind "finally native" |
| 0:05.4–0:06.5 | One card grows while its siblings fall away. The artwork never cuts | The Lindholm paper grows from its card to the hero page |
| 0:06.6–0:08.3 | Layers separate to about 34°, hold with a slow drift, hairlines join the corners | Page, keyword flags and criteria separate |
| 0:08.4–0:08.6 | Layers flatten while the app chrome **fades in** around them | **We go further:** the app physically folds open around the paper. No fade |
| 0:12.0–0:14.6 | Everything leaves upward, tiles roll in along an arc, one tile drops into the next scene | The two AI cards turn over and become provider tiles |
| 0:34.1–0:36.2 | Cards tuck into the icon | Papers slide behind the L, and the front one turns back into the blue page |

---

## 2. Copy

Type: **Geist 600, 68 px, −0.03em**, ink `#0A0A0B` on paper or bone `#F4F3F0` on obsidian. One line, centered on x 960, baseline zone y 84–152. No serif in the film layer. (The PDFs keep their own typeface. They are real documents.)

### Before → after

| v6 on screen | Problem | v7 on screen |
| --- | --- | --- |
| Full-text systematic reviews, finally native. | Good line, never explained | **Full-text systematic review is** `finally native` |
| Built in Rust with GPUI for macOS. | Jargon | **Import, screen and export in** `one desktop app` |
| Locus — Native full-text screening workspace | Caption for a window | *Cut* |
| Every PDF beside your protocol. | Obvious. Every tool does this | **Import from Covidence, Rayyan, RIS or a folder** |
| Built in Rust. Instant flips. | Jargon, and no reviewer's problem | **Each PDF finds its record** |
| AI checks every criterion. | Vague | **Every criterion, checked against the full text** |
| Every quote, verified in the PDF. / Verified in PDF | Said twice, sounds like a badge | **See the exact quote behind every verdict** |
| You make the call. One key. / Press I to include, U for unsure, or E to exclude. | Two lines for one idea | **Hide the AI until you decide**, with I, U and E keys labeled |
| Two AIs disagree. You decide. / Or hide AI until you decide. | Second feature lost in a footnote | **Compare two AI models. You make the call.** |
| Use the AI you already have. / Live usage and limits in Settings | Limits card proves nothing | **Use the AI you already have** |
| Or run models locally on Apple Silicon. | Jargon | **Or run one on your Mac** |
| 0 bytes of your papers leave your Mac. | Strong, keep | **0 bytes** of your papers leave your Mac |
| With a local model. Models download once. | Needed | With a local model. The model itself downloads once. |
| PRISMA 2020 & Covidence ready. | "Ready" says nothing | **Export PRISMA counts, Covidence notes and CSVs** |
| Light to dark. Down to the grain. | Decoration | *Cut.* The change to dark still happens, silently |
| Locus / Open source (MIT) | Never says what it is | **Locus** / Full-text screening for systematic reviews / Open source (MIT) |

### Headline schedule

`Headline` reads this table. No scene draws its own headline.

| id | In | Out | Text | Where |
| --- | --- | --- | --- | --- |
| h1 | 84 | 186 | Full-text systematic review is `finally native` | Center, two lines, 112 px |
| h2 | 192 | 288 | Import, screen and export in `one desktop app` | Center, two lines, 112 px |
| h3 | 316 | 432 | Import from Covidence, Rayyan, RIS or a folder | Top |
| h4 | 446 | 660 | Each PDF finds its record | Top |
| h5 | 740 | 1366 | Every criterion, checked against the full text | Top. **Runs across the B3/B4 join** |
| h6 | 1604 | 1712 | See the exact quote behind every verdict | y 700, on the page's own blank paper |
| h7 | 1788 | 1950 | Hide the AI until you decide | Top |
| h8 | 1976 | 2110 | Compare two AI models. You make the call. | Top |
| h9 | 2136 | 2240 | Use the AI you already have | Top |
| h10 | 2254 | 2374 | Or run one on your Mac | Top |
| h11 | 2400 | 2518 | 0 bytes / of your papers leave your Mac / qualifier | Stacked, see B6 |
| h12 | 2536 | 2640 | Export PRISMA counts, Covidence notes and CSVs | Top, bone |

- **In:** each word rises 22 px and goes 0 → 1 opacity over 20 frames, `glide`, 4 frames apart.
- **Out:** the whole line rises 16 px and goes to 0 over 14 frames.
- No blur. Smallest film-layer text is 26 px.
- An outgoing and an incoming headline never overlap in the same place.

---

## 3. The seven beats

| Beat | Frames | Time | Story | How it becomes the next beat |
| --- | --- | --- | --- | --- |
| **B1** Intro | 0–300 | 0.0–5.0 | What Locus is | Blue highlight → four blue card backs |
| **B2** Import | 300–732 | 5.0–12.2 | Works with your existing files | Lindholm card grows into the page |
| **B3** Explode | 732–1036 | 12.2–17.3 | Criteria meet the full text | Layers flatten as the app folds open |
| **B4** Verify | 1036–1716 | 17.3–28.6 | Four verdicts, two exact quotes | Page shrinks to a sheet on a pile |
| **B5** Judge | 1716–2112 | 28.6–35.2 | Decide blind, then compare two AIs | Two AI cards turn over into tiles |
| **B6** Your AI | 2112–2520 | 35.2–42.0 | Your accounts, or your own Mac | Light window turns dark in place |
| **B7** Export | 2520–2880 | 42.0–48.0 | Back into your workflow, end card | Papers tuck into the icon |

Signature 3D moments: **A** explode and fold open (B3), **B** single-camera verdict to quote (B4), **C** page turn, card flip and split (B5), **D** window becomes icon, papers tuck in (B7).

### Shared setup

**Stage.** One `perspective: 2400px` parent with origin (960, 540). Everything below it is `preserve-3d`.

**App world.** Coordinates are plate pixels (2880×1800). The camera has five tracks: `X`, `Z`, `TOP`, `rx`, `ry`. `TOP` is the screen y of the window's top edge. The rotation pivot is always world (1440, 900):

```
translate3d(960 + (1440 − X)·Z, TOP + 900·Z, 0) rotateX(rx) rotateY(ry) rotateZ(0) scale3d(Z,Z,Z)
then a child: translate3d(−1440px, −900px, 0)
```

With `TOP = 190` the window's top edge stays locked under the headline while the camera moves. This is what makes the push-ins feel like one shot.

**Plate map** (x, y, width, height, plate pixels):

| Region | Box |
| --- | --- |
| Sidebar | 0, 0, 528, 1800 |
| Tray and toolbar | 528, 0, 1608, 1800 |
| Page 1 | 692, 140, 1280, 1656 |
| Right panel | 2136, 0, 744, 1800 |
| "Analyze paper" button, P01 | 2403, 249, 210, 56 (center 2508, 277) |
| Chip "p. 1", P08 | 2226, 189, 88, 37 (center 2270, 208) |
| Quote, p. 1, P08 | 823, 664, 298, 25 |
| Local model card, P13 | 1023, 461, 1226, 504 |
| Settings dialog, P13 | 581, 301, 1718, 1198 |
| PRISMA dialog, P18-clean | 981, 508, 918, 783 |

**P01, P08 and P11 are pixel-identical** on the page except for highlights and the bottom pill. P08 and `light/P19` differ only by grain. That is what makes cut-free swaps possible.

---

### B1 · Intro · f0–300

**Frame 0 is the thumbnail:** icon and "Locus", complete and legible.

The icon is three planes cut from `locus-icon.svg` (`#squircle`, `#l-shape`, and the document group), all on the same 1024 viewBox.

| Frames | Action | Values |
| --- | --- | --- |
| 0 | Icon 300 px at (690, 540). Wordmark "Locus", 220 px, left edge x 880. Icon planes apart in depth | tile z 0, L z 46, page z 104. rx 12, ry −24 |
| 0–54 | Planes settle flat | All to 0, `glide` |
| 66–114 | **The blue page leaves the icon** toward the viewer and becomes the highlight block | Center (727, 511) → (960, 612). Size 69×85 → 760×150. Radius 12 → 28. z 0 → 180 → 0 |
| 66–114 | Tile and L move to (960, 236) at 120 px. The tile wipes the wordmark away as it crosses it | Wordmark `clip-path` follows the tile's edge |
| 84–114 | h1 words arrive. "finally native" is white on the block | |
| 114–186 | Hold | |
| 186–222 | Line 1 swaps. Inside the block, the text rolls up one line and the block widens 760 → 880 | |
| 222–288 | Hold h2 | |
| 288–300 | Text leaves. The block starts to close toward card size. Icon exits upward, off screen by 318 | |

The icon stays in frame **with its page missing**. That gap is the setup for the ending.

**Becomes B2:** at f300 the block is mid-morph. B2 evaluates the same function, so there is no cut.

**Sound:** f0 Dmaj9 chord. f66 soft lift (paper brush, 1900 Hz, −10 dB). f112 low thump (105 → 48 Hz, −6 dB) as the block lands. f204 one soft tick.

---

### B2 · Import · f300–732

| Frames | Action | Values |
| --- | --- | --- |
| 288–324 | Blue block becomes the back of a card: 300×392, radius 24, three white lines like the icon's page. Four are stacked | Center (960, 612) |
| 318–366 | **Deck fans and each card turns face up**, left to right, 6 frames apart | ry 180 → 0. x offsets −510, −170, 170, 510. y offsets 34, 0, 0, 34. rz −8, −2.6, 2.6, 8 |
| 366–432 | Hold | |
| 432–516 | **The folder card opens.** Four PDFs rise out of it into a row. The three export cards slide down behind them, and each citation row flies to the foot of its PDF | Papers from (1470, 640) to x 402, 774, 1146, 1518 at y 620, 8 frames apart, z 0 → 140 → 0 |
| 480–552 | **Each messy filename rolls up into its citation** | 8 frames apart |
| 552–660 | Hold | |
| 660–732 | **Lindholm lifts and grows into the hero page.** The others drop off the bottom, tilting away | See below |

**Source card faces** (white, built in the film layer, labels Geist Mono 26 px):

| Card | Label | Face |
| --- | --- | --- |
| 1 | `covidence.csv` | Header `Title, Authors, Year, Covidence #`, then four rows |
| 2 | `rayyan.csv` | Header `title, authors, year`, then the same four |
| 3 | `library.ris` | `TY  - JOUR`, `AU  - Lindholm, A.`, `PY  - 2024` |
| 4 | `PDFs` | Folder with four page edges showing |

Set product names in plain type. We have no approved Covidence or Rayyan logo files, so do not draw any.

**Paper cards:** 316×440. Real page crop (page 1 box, 1480 px tall) at 0.247, plus a 74 px foot. Text in the foot is 26 px.

| Plate | Before | After |
| --- | --- | --- |
| P01 | `download (3).pdf` | Lindholm et al., 2024 |
| P03 | `fulltext_final.pdf` | Mendez et al., 2025 |
| P04 | `article-2.pdf` | Bauer et al., 2023 |
| P05 | `main.pdf` | Kowalski et al., 2024 |

**The lift.** The Lindholm card *is* the page plane from the app world, seen small and cropped. Animate the plane's scale 0.247 → 0.50 and its bottom clip 176 px → 0. The foot slides down behind it. At f732 it matches the B3 camera: `X 1332, Z 0.50, TOP 140`.

**Sound:** four ascending card ticks at f330, 336, 342, 348 (F♯4, A4, B4, D5 at −11 dB). Paper brush at f440, 448, 456, 464. A soft tick as each name resolves: f504, 512, 520, 528. Low whoosh at f664.

---

### B3 · Explode, then fold open · f732–1036 · SIGNATURE A ✔

**Why it exists:** it shows the actual idea of the product. Your keywords and your criteria sit on top of the paper's full text.

| Track | Keys (frame: value) |
| --- | --- |
| `X` | 732: 1332, 828: 1480, 936: 1480, 1020: 1560, 1104: 2508 |
| `Z` | 732: 0.50, 828: 0.56, 936: 0.56, 1024: 0.5333, 1104: 0.80 |
| `TOP` | 732: 140, 828: 248, 936: 248, 1024: 190 |
| `rx` | 744: 0, 828: 8, 936: 7, 1024: 0 |
| `ry` | 744: 0, 828: 34, 936: 30, 1024: 0 |

The camera is still travelling toward the panel when the window becomes flat. **The full window is never held.**

**Four separate controls, all `smootherstep`.** Do not merge them. With one shared value the whole app window flashes at f732 (I hit this in testing).

| Control | Frames | Meaning |
| --- | --- | --- |
| `e` | 0 → 1 over 744–828, then 1 → 0 over 936–1024 | Keyword sheet depth |
| `fold` | 1 → 0 over 744–804 | Criteria panel swings out from behind the page |
| `out` | 0 → 1 over 776–828, then 1 → 0 over 936–1024 | Criteria panel floats forward |
| `c` | 1 until 936, then 1 → 0 over 936–1024 | How closed the app is. **At `c = 1` only the paper shows** |

| Plane (all plate P01) | Transform | Clip |
| --- | --- | --- |
| **Page** 692, 140, 1280, 1656 | z 0.02. Extra shadow at 25%·c | None. Use `page1-base` (no "Not screened" pill) until f1000, then P01. The pill is below the frame when they swap |
| **Keyword sheet** 692, 140, 1280, 1000. White at 42%·e, 2 px blue rim at 35%·e, plus the three real highlights | z 300·e + 0.04 | None |
| **Criteria** 2136, 0, 744, 1800, hinge on its left edge | dx −164·c − 396·out, dy −60·out, z 620·out − 6·fold + 0.06, ry 180·fold | Inset 456·c top, 700·c bottom. Left corners radius 28·c |
| **Tray** 528, 0, 1608, 1800, behind the page | z −2·c − 0.02 | Inset 140·c, 164·c, 4·c, 164·c. At `c = 1` it hides behind the page |
| **Sidebar** 0, 0, 528, 1800, hinge on its right edge | dx 200·c, z −8·c, ry −180·c | None. Opens like a book cover |

Highlight crops for the keyword sheet: green (1236, 504, 250, 28), red (940, 662, 126, 28), blue (825, 696, 162, 28).

- **The sidebar and the criteria panel need `backface-visibility: hidden`.** Each first appears exactly edge-on, at zero width, so it cannot pop in. Without this a mirrored back shows.
- Four corner hairlines join the page and the keyword sheet: 3 plate px, `rgba(10,10,11,0.28)`. Their length follows `e`.
- f852–888: two more hairlines draw from **"Adolescent population (12–17)"** to the red "aged 18 to 64", and from **"Randomized controlled trial"** to the green phrase. They retract over f908–932. Every row still reads "Not judged".

**Becomes B4:** at f1036, `e`, `out`, `fold` and `c` are 0 and rotation is 0. All planes sit on P01's exact pixels, so B4 draws the same window from the same tracks.

**Sound:** airy rise at f744 (−12 dB). Two soft ticks at f852 and f864 (A4, D5, −13 dB). Folding paper brush at f944. Warm thump at f1022 (−6 dB). Music thins from f1060.

---

### B4 · Verify · f1036–1716 · SIGNATURE B ✔

One camera, no cuts, 11.3 seconds.

#### Verdicts · f1036–1368

| Track | Keys |
| --- | --- |
| `X` | continues to 2508 at f1104, then holds |
| `Z` | 1104: 0.80, 1132: 0.80, 1296: 1.30 |
| `TOP` | 190 |

| Frame | Action |
| --- | --- |
| 1060–1112 | Cursor arrives from the lower right at **Analyze paper**, screen (960, 412) |
| **1120** | Click. The button dips to 0.97 |
| 1126–1146 | "Not screened yet", the button and "Sonnet" fold up and away (rx 0 → −88, hinge at the top). Tabs change from P01's strip to P08's |
| 1132 → | **The four criteria rows lift out of the list and travel to their verdict positions.** Descriptions and "Not judged" leave as each row lifts |

| Lands | Row | Label crop, P01 | Travels | Verdict, P08 | Chime |
| --- | --- | --- | --- | --- | --- |
| **1152** | Adolescent population (12–17) | 2190, 484, 380, 36 | +36, −213 | **Not met**, 2766–2850 × 276–300 | **D4** + thump |
| **1188** | Randomized controlled trial | 2190, 650, 380, 32 | +36, −318 | **Met**, 2812–2851 × 336–358 | **A4** |
| **1224** | Synchronous telehealth CBT | 2190, 817, 380, 34 | +36, −424 | **Met**, 2812–2851 × 397–419 | **B4** |
| **1260** | Validated anxiety scale | 2190, 948, 380, 36 | +36, −494 | **Met**, 2812–2851 × 458–480 | **D5** |
| **1302** | **Suggestion: Exclude**, reason, chips | | Rises 14 px, P08 y 100–236 | | **E5 + A5** |

Rows leave 30 frames before landing, arc through z 70, and land flat. The labels are the same glyphs at the same size in both plates, so the same crop travels the whole way. The dot and chevron come from P08 as the row lands. At f1310 the panel equals P08 exactly.

The pitches, order and gains are v6's, unchanged. The spacing goes from 39 frames to 36.

Hold f1302–1368. Bottom right, on the canvas at (1490, 1000), 26 px `inkSoft`, f1140–1356: **Sample paper, sped up.**

#### The quote · f1368–1520

| Frame | Action |
| --- | --- |
| 1318–1360 | Cursor moves to chip **p. 1**, screen (651, 460) |
| **1368** | Click. Cursor stays where it is in the world and leaves the frame with the panel |
| **1368–1446** | **One pan and push** from the panel to the sentence. `flyTo` from (2508, 269.2, zoom 1.30) to (1230, 760, zoom 1.80). It eases back to 1.23 in the middle. Peak speed is 46 px per frame |
| 1384–1400 | Sharp page tile fades up over identical pixels while the camera is fastest |
| **1440–1470** | **Amber draws across "Participants aged 18 to 64 years"**. The film's first amber |
| **1464** | Chime D5 + A5 |
| 1470–1520 | Hold. No headline. The sentence is the message |

#### Page 2 · f1520–1716

| Frame | Action |
| --- | --- |
| 1520–1590 | The page scrolls to page 2: camera y 760 → 2610, `glide`. Peak 86 px per frame, across mostly blank paper |
| **1584–1620** | Amber draws **"No participants under 18 years were enrolled at any participating"**, then "clinic" at f1616–1628 |
| **1626** | Chime G5 + D6, a fourth higher |
| 1604–1712 | **h6** on the page's own blank paper, y 700. No overlay or panel needed |

**Building the tall page.** The app zooms the PDF rather than the screenshot, so sharp versions exist at 160%, 170% and 130%. Placed at these positions they line up with P01 to within a pixel ✔:

| Tile | Source box | Scale | World position (top left) |
| --- | --- | --- | --- |
| Page 1 base | P01 692, 140, 1280×1260, then white to 1656 (removes the pill) | 1 | 692, 140 |
| Page 1 sharp | P06 580, 150, 1550×1490 | 1/1.6 | 694.5, 450.25 |
| Quote 1, amber | P09 801, 378, 502×39 | 1/1.7 | 824.35, 664.88 |
| Page 2 base | White 1280×1656 | 1 | 692, 1828 |
| Page 2 text | P07b 580, 884, 1550×770 | 1/1.3 | 695.1, 1829.5 |
| Page 2 sharp | P10 670, 235, 1400×400 | 1/1.7 | 818.2, 2319.7 |
| Quote 2, before | `P10-clean`, line rects below | 1/1.7 | Same mapping |

In P10 the amber line 1 is (870, 378)–(1890, 417) and line 2 is (681, 437)–(772, 468). `P10-clean` is made offline by dividing out the highlight color (section 6). Tested: the result is clean black on white ✔.

The amber draws by opening a `clip-path` on the amber tile above the clean one. Both stay mounted. **This replaces v6's `UnhighlightReveal`,** which used a runtime filter and disappeared at 99.8%.

**Becomes B5:** f1716–1764, the camera pulls back to (1332, 2631.6, zoom 0.56). Page 2 becomes a loose sheet, top left at screen (602, 90). Page 1 and the app chrome were dropped at f1640, while out of frame.

---

### B5 · Judge for yourself · f1716–2112 · SIGNATURE C ✔

#### Page turn · f1752–1830

The sheet is the top of a pile. Mendez (P16's page) lies directly beneath it, same position.

| Frames | Action | Values |
| --- | --- | --- |
| 1752–1812 | **Lindholm turns like a page** and leaves to the left | Hinge on its left edge. ry 0 → −165, x −700 over the last half, z 2. Plain white back |
| 1776–1830 | Mendez moves left as **its panel opens from behind it like a cover** | Page → top left (190, 226), scale 0.50. Panel ry 180 → 0, hinge on the page's right edge, to top left (886, 250), z 60, scale 1.15 |

Panel crop: P16 (2138, 96, 742, 430). It reads **"AI evidence hidden until you record a decision"** at about 31 px.

Below it at y 850: keycaps **I** Include, **U** Unsure, **E** Exclude. Caps 84 px at x 960, 1210, 1460. Labels 30 px.

#### Decide blind · f1830–1950

| Frame | Action |
| --- | --- |
| 1830–1872 | Hold on the hidden state |
| **1872** | **U goes down.** Mechanical key sound. The pill on the page changes to "Unsure" (P17) |
| 1874–1912 | **The cover lifts like a shade:** the P16 face turns up on its top edge (rx 0 → 96), showing P17's evidence already behind it |
| 1912–1950 | Hold. "Suggestion: Unsure", four rows. The human decided first |

#### Two AIs · f1950–2112

| Frames | Action | Values |
| --- | --- | --- |
| 1950–1998 | **The panel turns over.** On its back is the two-AI result. Page and keycaps drop off the bottom | ry 0 → 180, center (1312, 498) → (960, 560), z peak 220 |
| 1992–2034 | **It splits into two cards** that angle toward each other | x ∓425, ry ±18, rx 4 on the group, 780×300, radius 28, text at 1.45 |
| 2034–2112 | Hold with a drift of ±1.5° on ry | |

| Card | Label | Text, from P14 |
| --- | --- | --- |
| Left | **AI 1** | **Exclude**, red. "Enrolled ages up to 24." p. 1 |
| Right | **AI 2** | **Include**, green. "Reports ages 14 to 17 separately." p. 2 |
| Under both, z 60 | | "Ages 12 to 17 … **Differs**", P14 (2165, 455, 700, 40) |

**Labels.** P14 crops start at y 150, below its "Screener" tabs. Cover "Screener 1" (2160, 236, 126, 28) and "Screener 2" (2160, 339, 126, 28) with the panel fill and set "AI 1" and "AI 2" in Inter 600 from the first frame the back is visible. Better: recapture P14 from a normal project, where the app shows model names.

**Sound:** f1754 paper brush. f1872 key, −1 dB. f1880 E4 bell. f1956 card turn. f2004 A4, f2016 B♭4 (gentle tension), f2040 D5 (resolves). Same intervals as v6.

---

### B6 · Your AI, your Mac · f2112–2520

| Frames | Action | Values |
| --- | --- | --- |
| 2112–2164 | **The two AI cards turn over and shrink into provider tiles** (Claude and Local). Codex, Antigravity and OpenRouter roll up from below along the same arc. "Differs" drops away | Tile 210×210, radius 48 |
| 2164–2236 | Hold the arc ✔ | `translateZ(-1500) rotateY(a) translateZ(1500)`, a = −24, −12, 0, 12, 24. y −16·\|i\|^1.6. Group rx 10, center (960, 600) |
| **2240** | Cursor presses **Local** (center tile) | Dips to 0.95 |
| 2244–2292 | **Local grows into the real model list.** The other four fly outward along the arc | Tile rect → P13 card box at zoom 1.15, 1410×580, center (960, 620) |
| 2292–2340 | Four models get a passing highlight, 12 frames apart | Gemma 4 26B, Qwen4 35B, Qwen3.5 4B, MedGemma 2 26B |
| 2340–2376 | Hold | |
| 2376–2432 | **Pull back.** The list turns out to be inside Settings, inside the app window | Zoom 1.15 → 0.40, clip opens card → dialog → window. Ends `TOP 350`, 1152×720 |
| 2424–2448 | Settings drops away and the scrim lifts, leaving the workspace | `light/P19` |
| 2400–2424 | **h11:** "0 bytes" 132 px at y 146, second line 44 px at y 244, qualifier 28 px at y 300 | |
| **2448–2508** | **A clean edge crosses the frame left to right. Paper becomes obsidian** | One x value, −60 → 1980, clips the dark canvas, dark headline and `dark/P19` together |
| 2508–2520 | Hold in the dark | |

Tiles in order: Claude, Codex, Local, Antigravity, OpenRouter. Use the marks in `ProviderTiles.tsx`, with a 28 px name under each. Drop `LimitsSampleCard`.

**Sound:** pentatonic tile ticks at f2136, 2142, 2148, 2154, 2160 (A4, B4, D5, E5, F♯5). f2240 click. Model ticks f2292, 2304, 2316, 2328. **Music nearly stops at f2396. f2412: the deep "0 bytes" anchor.** f2448 panned swell. f2478 chime D4 + A4 + D5.

---

### B7 · Export, tuck in, end · f2520–2880 · SIGNATURE D ✔

#### Export · f2520–2640

Five cards rise out of the dark window, which moves back to z −700 and dims to 35%. Group center (960, 620), rx 6.

| Card | x, y | rz | z | Face |
| --- | --- | --- | --- | --- |
| `decisions.csv` | −640, 40 | −9 | 20 | Paper, decision, reason |
| `evidence.csv` | −420, 0 | −4 | 60 | Criterion, quote, page |
| **PRISMA** (P18-clean dialog at 0.60) | 0, 0 | 0 | 160 | Real counts: 6 assessed, 2 excluded, 4 included |
| Covidence note | 420, 0 | 4 | 60 | "Exclude", then the reason |
| `protocol.md`, `criteria.json` | 640, 40 | 9 | 20 | Both names, one under the other |

File cards are 320×430, `#F8F8F9`, radius 24. Left cards align their names left and right cards align right, so nothing hides behind the center card ✔. All rows use the synthetic papers.

Cards leave the window 6 frames apart from f2520 and settle by f2572. Hold to f2640. Highlight **Copy summary** at f2592.

#### Tuck · f2640–2724

| Frames | Action | Values |
| --- | --- | --- |
| 2640–2688 | **The dark window becomes the icon's tile** | 1152×720 → 451×451, radius 18 → 110, center (960, 640). Plate content fades to the tile's own gradient while small |
| 2640–2680 | Cards gather into a small fan above the tile. The faces that remain are the four papers | Scale → 0.20, rz ±13.5 and ±4.5, spacing 120 |
| 2656–2684 | The **L** rises into place in front | z 200 → 40 |
| 2676–2712 | **Papers slide down behind the L** | Scale 0.20 → 0.10, spacing 120 → 6, rz → 0. Base point at icon unit (638, 560) |
| 2696–2720 | **The front paper turns over and is the blue page again**, landing on the icon's own page | ry 0 → 180. Icon units (520, 268)–(756, 558) |
| **2720** | Settle. Three planes flatten to the real icon | |

Depth order: tile 0, papers 10–13, L 40. At f2724 swap to `locus-icon.svg` whole, 560 px. Same pixels.

#### End card · f2712–2880

| Element | Spec |
| --- | --- |
| Icon | 560 → 176 px, center (960, 640) → (960, 286), f2720–2756 |
| **Locus** | Geist 600, 148 px, y 470 |
| Full-text screening for systematic reviews | 44 px, bone, y 596 |
| Open source (MIT) | 30 px, `boneSoft`, y 662 |
| `github.com/ifeakinloye/locus` ↗ | Blue pill, 34 px, 76 px tall, y 772 |
| macOS Apple Silicon      Windows preview | 28 px, `boneSoft`, 48 px gap, no divider, y 884 |

Text rises in f2728–2764. **Completely still f2764–2880** (1.9 s).

**Sound:** five ascending ticks f2536–2560. Paper brushes f2676, 2684, 2692, 2700. **f2720 wooden click as the page seats.** f2724 full Dmaj9, fading to silence by f2876.

---

## 4. Audio

Keep the felt piano, the reverb and every synth function in `generate-audio.py`. Change only the timeline. Set `TOTAL_FRAMES = 2880`.

**The verdict chimes are protected.** Same functions, pitches and gains as v6:

```python
add_stereo(buf, 1152, soft_thump(120.0, 56.0, 0.26), gain_db=-2.5, pan=0.18)
add_stereo(buf, 1152, warm_bell(293.66, 0.45, 0.16), gain_db=-5.5, pan=0.18)        # D4  Not met
add_stereo(buf, 1188, warm_bell(440.00, 0.48, 0.26), gain_db=-4.0, pan=0.22)        # A4  Met
add_stereo(buf, 1224, warm_bell(493.88, 0.50, 0.28), gain_db=-3.5, pan=0.22)        # B4  Met
add_stereo(buf, 1260, warm_bell(587.33, 0.56, 0.30), gain_db=-3.0, pan=0.22)        # D5  Met
add_stereo(buf, 1302, glass_chime([659.25, 880.00], 1.1), gain_db=-5.5, pan=0.20)   # E5+A5 Suggestion
add_stereo(buf, 1368, wooden_click(1650.0, 240.0, 0.065), gain_db=-1.5, pan=-0.10)  # p. 1
add_stereo(buf, 1464, glass_chime([587.33, 880.00], 1.6), gain_db=-2.5)             # quote, p. 1
add_stereo(buf, 1626, glass_chime([783.99, 1174.66], 1.7), gain_db=-2.0)            # quote, p. 2
```

**Pad level** (`ramp` calls, frame to frame, from → to):

| Frames | Level | Why |
| --- | --- | --- |
| 0–300 | 0.24 → 0.50 | Intro opens |
| 300–1040 | 0.50 → 0.60 | Import and explode |
| 1040–1130 | 0.60 → 0.10 | Hush before the verdicts |
| 1130–1150 | 0.10 → 0.08 | A breath |
| 1150–1310 | 0.08 → 0.54 | Blooms under the chimes |
| 1310–1716 | 0.54 → 0.84 | Quotes, the warmest moment |
| 1716–2112 | 0.70 → 0.56 | Judgment |
| 2112–2388 | 0.56 → 0.50 | Your AI |
| 2388–2412 | 0.50 → 0.22 | Falls away for "0 bytes" |
| 2412–2448 | 0.22 → 0.28 | |
| 2448–2520 | 0.28 → 0.80 | Light to dark |
| 2520–2720 | 0.70 → 0.52 | Export and tuck |
| 2720–2860 | 0.66 → 0.05 | Final chord decays |
| 2860–2880 | 0.05 → 0 | |

Levels must join: begin each ramp at the previous ramp's end value, or bridge the gap over 20 frames. v6 steps from 0.84 to 0.72 at one frame.

**Piano chords.** Reuse v6's voicings in order, starting at frames 6, 112, 306, 440, 560, 668, 756, 900, 1024, 1312, 1450, 1596, 1762, 1890, 1984, 2120, 2256, 2458, 2540, 2650, and the rich Dmaj9 at **2724**. No chord between f1060 and f1302.

---

## 5. Motion contract

### What caused v6's hitches

| Cause | Where | v7 rule |
| --- | --- | --- |
| Blur switched to `undefined` mid-shot | `Act1:76`, `Act5:75`, `Act6:153`, `PlateStage:79` | **No animated `filter`.** Depth comes from z, scale and shadow |
| `perspective()` inside some transforms but not others | `Act1:167`, `Act2:347`, `Act8:235` | One `perspective` property, on `Stage` only. Every plane uses `poseTransform` |
| Springs stretched to a length without a rest threshold | 55 `springAt` calls in scenes, **0** set `restThreshold` | One-shot moves use `ramp`. Any remaining spring uses `settle` |
| Things appearing and vanishing mid-move | 26 `: null}` branches in scenes | Mount rule below |
| Separate curves joined with different speeds | `Act2:98`, `Act5:51`, `Act8:45` | One `track` per value |
| Empty canvas between acts | 0:10.5, 0:42.5 | Every beat hands over an object |

### Rules

1. **Everything is a pure function of the global frame.** Scenes do not use local time. `Sequence` is not used for picture.
2. **One value, one track.** Never write `if (frame < a) … else …` for a position, scale or angle.
3. **Mount rule.** An element may appear or disappear only when it is (a) fully off screen, (b) exactly edge-on, (c) fully covered, or (d) on top of identical pixels. Say which in a comment.
4. **Opacity, `clip-path`, `overflow` and `filter` go on leaf planes only.** On a `preserve-3d` parent they flatten the whole 3D scene in one frame.
5. **No coplanar planes.** Stack them at least 0.02 px apart in z.
6. **Static filters and shadows are fine.** Animate a shadow by changing the opacity of a separate shadow plane.
7. **Morphing rectangles are drawn as SVG `<rect>`.** CSS `width` and `height` snap to whole pixels and shimmer.
8. **Text is laid out at its largest size and scaled down.** Never animate `font-size`, `letter-spacing` or font weight.
9. **No `will-change`,** and no rounding of transforms to whole pixels.
10. **No overshoot on cameras, pages or headlines.** Only keycaps, tiles and the icon settle may overshoot, by 1–2%.
11. **During a hold, at most one thing drifts,** as part of the same track that brings it in and out.
12. **Preload every plate** with `prefetch()` at the composition root, so Studio playback does not flash.

### Add to `motion.ts`

Keep the current exports until the v6 scenes are deleted. This code compiles under the repo's strict config. Measured: the last frame of a 2000 px, 60-frame move is 0.04 px (`glide`) or 0.09 px (`smootherstep`). The B4 pan ends with a 0.014 px step.

```ts
/** Zero velocity at both ends. */
export const smoothstep = (u: number): number => u * u * (3 - 2 * u);

/** Zero velocity and zero acceleration at both ends. */
export const smootherstep = (u: number): number => u * u * u * (u * (6 * u - 15) + 10);

/** Quick departure, long glide, and still lands with zero velocity and acceleration. */
export const glide = (u: number): number => smootherstep(u ** 0.78);

/** Clamped progress from frame `a` to frame `b`. The default for every one-shot move. */
export function ramp(
  frame: number,
  a: number,
  b: number,
  ease: (u: number) => number = smootherstep,
): number {
  return ease(Math.min(1, Math.max(0, (frame - a) / (b - a))));
}

export type Key = readonly [frame: number, value: number];

/**
 * One value through many keyframes with continuous velocity (monotone cubic Hermite).
 * It never overshoots, rests where a value repeats, and passes through every other key
 * without stopping.
 */
export function track(frame: number, keys: readonly [Key, Key, ...Key[]]): number {
  const n = keys.length;
  const at = (i: number): Key => keys[Math.min(n - 1, Math.max(0, i))] ?? keys[0];
  if (frame <= at(0)[0]) return at(0)[1];
  if (frame >= at(n - 1)[0]) return at(n - 1)[1];

  let i = 0;
  while (frame >= at(i + 1)[0]) i += 1;

  const width = (k: number) => at(k + 1)[0] - at(k)[0];
  const slope = (k: number) => (at(k + 1)[1] - at(k)[1]) / width(k);
  const tangent = (k: number): number => {
    if (k <= 0 || k >= n - 1) return 0;
    const before = slope(k - 1);
    const after = slope(k);
    if (before * after <= 0) return 0;
    const w1 = 2 * width(k) + width(k - 1);
    const w2 = width(k) + 2 * width(k - 1);
    return (w1 + w2) / (w1 / before + w2 / after);
  };

  const h = width(i);
  const u = (frame - at(i)[0]) / h;
  const u2 = u * u;
  const u3 = u2 * u;
  return (
    (2 * u3 - 3 * u2 + 1) * at(i)[1] +
    (u3 - 2 * u2 + u) * h * tangent(i) +
    (3 * u2 - 2 * u3) * at(i + 1)[1] +
    (u3 - u2) * h * tangent(i + 1)
  );
}

export interface View {
  readonly x: number;
  readonly y: number;
  readonly zoom: number;
}

/**
 * Pan and zoom along one optimal arc (van Wijk and Nuij, 2003): the camera eases back,
 * crosses, and eases in as a single move. `u` is already eased progress.
 */
export function flyTo(from: View, to: View, u: number, rho = 1.1, viewWidth = 1920): View {
  const w0 = viewWidth / from.zoom;
  const w1 = viewWidth / to.zoom;
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const d = Math.hypot(dx, dy);
  if (d < 1e-6) return { x: to.x, y: to.y, zoom: from.zoom * (to.zoom / from.zoom) ** u };

  const r2 = rho * rho;
  const b0 = (w1 * w1 - w0 * w0 + r2 * r2 * d * d) / (2 * w0 * r2 * d);
  const b1 = (w1 * w1 - w0 * w0 - r2 * r2 * d * d) / (2 * w1 * r2 * d);
  const r0 = Math.log(Math.sqrt(b0 * b0 + 1) - b0);
  const r1 = Math.log(Math.sqrt(b1 * b1 + 1) - b1);
  const s = (u * (r1 - r0)) / rho;
  const along =
    (w0 / (r2 * d)) * (Math.cosh(r0) * Math.tanh(rho * s + r0) - Math.sinh(r0));
  const w = (w0 * Math.cosh(r0)) / Math.cosh(rho * s + r0);
  return { x: from.x + dx * along, y: from.y + dy * along, zoom: viewWidth / w };
}

export interface Pose {
  readonly x: number;
  readonly y: number;
  readonly z?: number;
  readonly rx?: number;
  readonly ry?: number;
  readonly rz?: number;
  readonly scale?: number;
}

const n4 = (v: number): string => String(Math.round(v * 10_000) / 10_000);

/** Always the same six functions in the same order, so Chrome never changes pipeline. */
export function poseTransform({ x, y, z = 0, rx = 0, ry = 0, rz = 0, scale = 1 }: Pose): string {
  return (
    `translate3d(${n4(x)}px, ${n4(y)}px, ${n4(z)}px) rotateX(${n4(rx)}deg) ` +
    `rotateY(${n4(ry)}deg) rotateZ(${n4(rz)}deg) scale3d(${n4(scale)}, ${n4(scale)}, ${n4(scale)})`
  );
}

export function lerpPose(a: Pose, b: Pose, u: number): Pose {
  const mix = (p = 0, q = 0): number => p + (q - p) * u;
  const s0 = a.scale ?? 1;
  return {
    x: mix(a.x, b.x),
    y: mix(a.y, b.y),
    z: mix(a.z, b.z),
    rx: mix(a.rx, b.rx),
    ry: mix(a.ry, b.ry),
    rz: mix(a.rz, b.rz),
    scale: s0 * ((b.scale ?? 1) / s0) ** u,
  };
}

/** For the few springs that remain (keycaps, tiles). Never lands with a visible snap. */
export function settle(
  frame: number,
  fps: number,
  config: SpringPreset,
  durationInFrames: number,
): number {
  return springAt(frame, fps, config, { durationInFrames, restThreshold: 0.0001 });
}
```

Also change `springAt` so `restThreshold` defaults to `0.0001` whenever `durationInFrames` is set.

| Use | Function |
| --- | --- |
| Object moves, page growth, headline words | `ramp(f, a, b, glide)` |
| Explode, flatten, page turn, theme edge | `ramp(f, a, b)` |
| Camera values with several keys | `track` |
| Camera pan with zoom | `flyTo` with `ramp(…, glide)` |
| Keycap, tile press | `settle` |

---

## 6. Build plan

### Shared base (one person, first)

| File | Contents |
| --- | --- |
| `src/lib/motion.ts` | Section 5 additions |
| `src/lib/video.ts` | `durationInFrames: 2880` |
| `src/lib/tokens.ts` | `paper: "#F3F1EA"` |
| `src/lib/timeline.ts` | Beat ranges, headline table, sound cues. The only place frame numbers live |
| `src/lib/plates.ts` | Plate map, tile table, `P09` and `P10` line rects |
| `src/lib/handoffs.ts` | Poses at each join, below |
| `src/three/Stage.tsx` | Perspective parent |
| `src/three/Plane.tsx` | A plate crop at a `Pose`, with optional clip, radius and `backface` |
| `src/three/AppWorld.tsx` | The five-track app camera |
| `src/three/Hairline3D.tsx` | A line between two 3D points |
| `src/components/Headline.tsx` | Draws the headline table |
| `src/components/IconLayers.tsx` | Tile, L and page as separate planes |
| `src/components/BlueDoc.tsx` | Blue page, card back and highlight block as one SVG |
| `scripts/build-plates-v7.py` | Writes `plates/v7/P10-clean.png` and `page1-base.png` |

`Hairline3D`: for a direction (dx, dy, dz), apply `rotateZ(atan2(dy, dx)) rotateY(−atan2(dz, hypot(dx, dy)))`, with the origin at the left end.

Highlight removal, tested on P10. Run once per line rect:

```python
r = plate[y0:y1, x0:x1].astype(float)
column = np.percentile(r[8:-8], 90, axis=0)          # highlight color in each column
padded = np.pad(column, ((30, 30), (0, 0)), mode="edge")
fill = np.stack([np.median(padded[i:i + 61], axis=0) for i in range(len(column))])
gray = np.clip((r / np.maximum(fill, 1)).min(axis=2) * 255, 0, 255)
plate[y0:y1, x0:x1] = gray[..., None]
```

The 61-column median matters. Without it the tall "l" in "clinic" disappears.

### Then five lanes in parallel

| Lane | Files | Difficulty |
| --- | --- | --- |
| **1** | `beats/B1Intro.tsx`, `beats/B2Import.tsx`, `components/SourceCard.tsx`, `components/PaperCard.tsx` | Medium |
| **2** | `beats/B3Explode.tsx`, `beats/B4Verify.tsx`, `three/PageStrip.tsx`, `components/VerdictRows.tsx` | **Highest. Strongest engineer** |
| **3** | `beats/B5Judge.tsx`, `components/TwoAiCards.tsx` | High |
| **4** | `beats/B6YourAi.tsx`, `beats/B7Export.tsx`, `components/ExportCard.tsx` | High |
| **5** | `scripts/generate-audio.py`, `scripts/qa-v7.mjs`, `compositions/LocusLaunch.tsx` | Medium |

Each beat is `FC<{ readonly frame: number }>` and returns its planes. `LocusLaunch` mounts one `Stage`, one canvas, one `Headline`, one `FilmGrain`, and each beat for its range.

### Joins

Both beats must draw the same picture at the join. Neither lane may change these numbers alone.

| Frame | Object | State |
| --- | --- | --- |
| 300 | Blue block | `blueDocAt(300)`, exported from `handoffs.ts` |
| 732 | Lindholm page | `X 1332, Z 0.50, TOP 140`, flat, no clip |
| 1036 | App window | `appCameraAt(1036)`, all four B3 controls at 0, P01 |
| 1716 | Page 2 | View (1230, 2610, zoom 1.80), both quotes amber |
| 2112 | Two AI cards | x ∓425, ry ±18, from `twoAiAt(2112)` |
| 2520 | Dark window | `TOP 350, Z 0.40`, `dark/P19` |

### Delete once v7 passes

`Act1`–`Act8`, `EditorialRail`, `PlateStage`, `LocusBracket`, `LimitsSampleCard`, unused spring presets, and the old v6 files in `qa-frames/`. Update `PRIVACY_AUDIT.md` to v7.

### Plates not used

P02, P11, P12, P13a, P15a, P15b, P18, P18b and C01. The exclude animation was a good shot, but a second decision beat costs 2 seconds, and **U in blind mode proves more**: a person decides, then sees the AI. If the user misses it, C01 can replace the hold at f1470–1520 at the cost of page 2.

---

## 7. Done means

| Check | Pass |
| --- | --- |
| `npx tsc --noEmit` | 0 errors |
| **Joins** | Render frames 300, 732, 1036, 1716, 2112 and 2520 with each neighboring beat alone. Mean difference below 0.5 of 255 |
| **Landings** | For every landing frame L, the change from L to L+1 is no larger than from L−1 to L |
| **No empty canvas** | Outside the headline, at least 6% of pixels differ from the canvas on every frame |
| **No banned code** | `grep -rnE "blur\(|perspective\(|will-change|Sequence" src/beats src/three` returns nothing |
| **Amber** | No amber before f1440 |
| **Text** | "Screener", "PubMed" and "hallucination" never appear. Film text is 26 px or larger |
| **Verdict sync** | Each chime within 1 frame of its row landing |
| **Privacy** | Synthetic papers only. No account, email, usage or local path |
| **Real viewing** | Watch the full film once at normal speed with sound, once muted, and once at phone size |

**Risk order.** Build and approve B3 and B4 first. If time runs short, simplify B2's filename roll, then B7's file faces. Never cut the fold-open, the verdict-to-quote pan or the tuck.

**Not yet proven.** I tested still poses and checked speeds numerically. I have not watched motion at speed. The B1 page morph, B2 folder opening, the tile-to-list growth in B6 and the final blue page turn have specified values but no test render. Check those first in Studio.
