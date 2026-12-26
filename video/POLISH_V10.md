# POLISH V10 — micro-craft pass

**For:** three Sonnet 5.6 lanes and one integrator.
**Film:** 2880 frames, 60 fps, 1920×1080, `LocusLaunch`.
**Base commit:** `96ecc45`.

Every change below was built and rendered in a scratch copy of `video/` before it was written down. The diffs in sections 4 to 7 are that code. Apply the diff for your lane, render the frames in its checklist, look at them, and fix what looks wrong. Don't rewrite the approach from the prose.

## 1. What makes the reference feel expensive

Four habits from the "Sheet" film, and where this film broke them.

| Habit | Where v9 broke it |
|---|---|
| Nothing dissolves. An object leaves by moving, turning over or going behind something. | Settings melts into the window (f2424–2448). The Revealed panel melts into AI 1 (f1972–1996). Export cards melt into papers (f2646–2672), and the window melts into the icon tile (f2668–2688). |
| A press has three parts: the pointer dips, the target gives way, and both spring back. | The pointer was small and only shrank. The targets barely reacted. |
| Every landing has a consequence. | Dots, pills and verdicts arrived without weight. |
| The app reacts before the click. | Nothing had a hover state. |

### Defects found frame by frame

| Frame | Defect | Fixed in |
|---|---|---|
| 1118–1124 | Black and white slivers beside `Analyze paper`. The crop box is 1 px off. | Lane 1 |
| 1126–1269 | The window's top-right corner goes square, then snaps round at f1270. | Lane 1 |
| 172–186, 286–298 | The top headline line fades while the block text under it rolls. | Lane 1 |
| ~510 | The record pill and its citation show as a double image. | Lane 1 |
| 1872 | The decision pill and evidence lines swap in one frame. | Lane 2 |
| 1966–1996 | Panel rows are cropped while it shrinks, then dissolve. | Lane 2 |
| 2010–2036 | The `Differs` strip fades in as an empty pill. | Lane 2 |
| 2140 | The Local card jumps from 324 to 236 px wide in one frame. | Lane 3 |
| 2248–2272 | The Local icon ghosts through the model list. | Lane 3 |
| 2424–2448 | Settings dissolves. | Lane 3 |
| 2646–2688 | PRISMA, files, papers, window and tile are all see-through at once. | Lane 3 |
| 2708 | The blue page is exactly edge-on, so one frame is blank. | Lane 3 |

## 2. Contract

**Don't move these.**
- Audio sync: `1120 1152 1188 1224 1260 1302 1368 1872 2240 2412 2448 2528 2720`
- Joins: `300 732 1036 1716 2112 2520`

**Don't add these.** `blur(`, `perspective(`, `will-change`, `<Sequence>`. The existing matches are allowed: the static canvas glows in `CanvasBackdrop.tsx`, and the comments and unused helper in `motion.ts`.

**Frozen files.** `lib/*`, `three/*`, `Headline.tsx`, `Keycap.tsx`, `CanvasBackdrop.tsx`, `FilmGrain.tsx`, `IconLayers.tsx`, `ProviderTiles.tsx`, `compositions/*`, `Root.tsx`. `PaperCard.tsx` and `ExportCard.tsx` need no change either. Corrected plate boxes are local constants in the file that uses them, so `REGIONS` stays as it is.

**Fades that stay.** Headline words, shadows, rims and click rings, the tab selection at f1126–1146, and the papers already hidden under the blue page at f2712–2720.

### Rules learned while building this

1. **A flip lasts an odd number of frames.** Edge-on then falls between two frames. With an even length the card disappears for one frame.
2. **Both faces of a flip share the dimension along the turning axis.** Use height for `ry` and width for `rx`. Otherwise the swap shows as a jump.
3. **Don't hide backfaces to swap faces.** Perspective moves edge-on by a few degrees for off-center cards, so a hidden face vanishes a frame early. Swap at progress 0.5 instead.
4. **Round panel-sized crops with `borderRadius` and `overflow: hidden` on a 2D child.** Chrome ignored `round` in `clip-path: inset()` on these large plate layers.
5. **Move the plane, not text inside a masked box.** Text in a still masked box snaps to whole pixels, which shows as a jolt at each end of the ease (B1, f189 and f216 in testing).
6. **Cards stacked out of sight cast no shadow.** Ramp the shadow in as they separate.
7. **Parallel cards that overlap keep their depth order.** Lift the inner pair further than the outer pair.
8. **A sheen is a skewed rectangle,** not a gradient animated across the whole face.

## 3. Lanes and file ownership

| Step | Files | Runs |
|---|---|---|
| **0. Shared cursor** | `components/Cursor.tsx` | First, by the integrator |
| **Lane 1** | `beats/B1Intro.tsx` `beats/B2Import.tsx` `beats/B3Explode.tsx` `beats/B4Verify.tsx` `components/BlueDoc.tsx` `components/SourceCard.tsx` `components/VerdictRows.tsx` | After step 0 |
| **Lane 2** | `beats/B5Judge.tsx` `components/TwoAiCards.tsx` | After step 0 |
| **Lane 3** | `beats/B6YourAi.tsx` `beats/B7Export.tsx` | After step 0 |

No file appears twice. `Cursor.tsx` is listed under Lane 1 in the brief, but lanes 2 and 3 import its spring helpers, so it has to land before any lane starts. Each lane typechecks alone on top of step 0, so the lanes can run in parallel and land in any order.

### Applying a diff

From the repo root, with `N` set to `0`, `1`, `2` or `3`:

```sh
N=1
awk -v n="$N" '$0=="<!-- patch " n " -->"{f=1;next} f&&/^```diff$/{p=1;next} p&&/^```$/{exit} p' video/POLISH_V10.md > "/tmp/v10-$N.patch"
git apply --check "/tmp/v10-$N.patch" && git apply "/tmp/v10-$N.patch"
```

## 4. Step 0 — the cursor

**File:** `video/src/components/Cursor.tsx`

| Property | v9 | v10 |
|---|---|---|
| Height at rest | 44 px in B4, 46 px in B6 | 56 px in B4, 58 px in B6 |
| Outline | 3-unit white stroke | 4.2-unit white stroke around ink, with soft corners |
| Shadow | One | Two layers that tighten as the pointer presses down |
| Lean | None | Up to 9°, from velocity over 4 frames. Always 0° while hovering |
| Hover | None | 1.00 → 1.12 on arrival |
| Press | 1.00 → 0.84 | 1.12 → 0.92 at contact, then about 1.19 seven frames later, then settles |
| Click ring | Thin border at up to 60% opacity | A blue ring from 0.2 to 1.1 times the cursor height, plus a soft disc, over 20 frames |

The press accelerates over the 5 frames before the click, so contact lands on the audio frame. The user asked for the pointer to be larger when pressed: it is above rest size for the whole press apart from the 3 frames around contact. `PRESS_DEPTH` controls that dip. Set it to `0.12` (from `0.2`) if the pointer should never go below rest size.

Shared helpers: `ringDown`, `popIn`, `pressAt`, `hoverAt`, `cursorFeel`.

### Code

<!-- patch 0 -->
```diff
diff --git a/video/src/components/Cursor.tsx b/video/src/components/Cursor.tsx
--- a/video/src/components/Cursor.tsx
+++ b/video/src/components/Cursor.tsx
@@ -1,72 +1,153 @@
 import type { FC } from "react";
 
-import { EASE, type CursorState } from "../lib/motion";
+import { ramp, smoothstep, type CursorState, type Point } from "../lib/motion";
 import { COLORS } from "../lib/tokens";
 
+// ---------------------------------------------------------------------------
+// Feel: lean, hover, press. Pure functions of the frame, shared by B4 and B6.
+// ---------------------------------------------------------------------------
+
+/** Damped ring-down from 1 at `t = 0`: dips past zero once, then dies by `4 * tau`. */
+export const ringDown = (t: number, tau: number, period: number): number =>
+  t < 0 ? 0 : Math.exp(-t / tau) * Math.cos((2 * Math.PI * t) / period) * (1 - ramp(t, 2.5 * tau, 4 * tau));
+
+/** 0 at `start`, overshoots once, exactly 1 from `start + 4 * tau`. For anything that pops in. */
+export const popIn = (frame: number, start: number, tau = 3.4, period = 14): number =>
+  frame <= start ? 0 : 1 - ringDown(frame - start, tau, period);
+
+/** 0 to 1 press depth: accelerates down into the click frame, then rebounds past rest. */
+export const pressAt = (frame: number, click: number, tau = 7, period = 14): number =>
+  frame <= click
+    ? ramp(frame, click - 5, click, (u) => u * u)
+    : ringDown(frame - click, tau, period);
+
+export interface HoverWindow {
+  /** Hover grows from `enter` to `arrive` and lets go from `leave` to `gone`. */
+  readonly enter: number;
+  readonly arrive: number;
+  readonly leave: number;
+  readonly gone: number;
+}
+
+export const hoverAt = (frame: number, w: HoverWindow): number =>
+  ramp(frame, w.enter, w.arrive) - ramp(frame, w.leave, w.gone);
+
+export interface CursorFeelScript {
+  /** Screen position of the tip. */
+  readonly at: (frame: number) => Point;
+  readonly hovers: readonly HoverWindow[];
+  /** Click frames, and where the ring stays pinned. */
+  readonly clicks: readonly { readonly frame: number; readonly at: (frame: number) => Point }[];
+}
+
+export interface CursorFeel extends CursorState {
+  /** Lean in degrees about the tip. Always 0 while hovering. */
+  readonly rz: number;
+}
+
+const HOVER_GROW = 0.12;
+const PRESS_DEPTH = 0.2;
+const PRESS_TILT = -5;
+const RING_FRAMES = 20;
+const MAX_LEAN = 9;
+
+export function cursorFeel(frame: number, { at, hovers, clicks }: CursorFeelScript): CursorFeel {
+  const hover = hovers.reduce((sum, w) => sum + hoverAt(frame, w), 0);
+  const press = clicks.reduce((sum, c) => sum + pressAt(frame, c.frame), 0);
+
+  // The tail trails the tip like a light pendulum: velocity over 4 frames, read 2 frames late.
+  const a = at(frame - 4);
+  const b = at(frame);
+  const drag = (0.92 * (b.x - a.x) - 0.39 * (b.y - a.y)) / 4;
+  const lean = MAX_LEAN * Math.tanh(drag / 16) * (1 - hover);
+
+  return {
+    position: b,
+    scale: 1 + HOVER_GROW * hover - PRESS_DEPTH * press,
+    rz: lean + PRESS_TILT * press,
+    pressed: press > 0.5,
+    ripples: clicks
+      .filter((c) => frame >= c.frame && frame < c.frame + RING_FRAMES)
+      .map((c) => ({ at: c.at(frame), progress: (frame - c.frame) / RING_FRAMES })),
+  };
+}
+
+// ---------------------------------------------------------------------------
+// Drawing
+// ---------------------------------------------------------------------------
+
 export interface CursorProps {
-  /** From `interpolateCursor`. Coordinates are relative to the nearest positioned parent. */
-  readonly state: CursorState;
+  /** From `cursorFeel`. Coordinates are relative to the nearest positioned parent. */
+  readonly state: CursorState & { readonly rz?: number };
   /** Arrow height in px. */
   readonly size?: number;
-  readonly rippleColor?: string;
-  readonly opacity?: number;
+  readonly ringColor?: string;
 }
 
-const VIEWBOX = { width: 23, height: 33 } as const;
+const VIEWBOX = { width: 24, height: 34 } as const;
 /** The arrow tip inside the viewBox. */
-const HOTSPOT = 2;
+const HOTSPOT = { x: 2.6, y: 2.2 } as const;
+const ARROW =
+  "M2.6 2.2 V26.4 L8.3 21.2 L12.1 30.2 Q12.5 31.1 13.4 30.7 L16.2 29.5 Q17.1 29.1 16.7 28.2 L12.9 19.4 H20.6 Z";
 
-export const Cursor: FC<CursorProps> = ({
-  state,
-  size = 34,
-  rippleColor = COLORS.blueBright,
-  opacity = 1,
+/** One crisp ring and a soft disc leaving the click point. SVG, so the edge stays subpixel. */
+const ClickRing: FC<{ readonly at: Point; readonly progress: number; readonly size: number; readonly color: string }> = ({
+  at,
+  progress,
+  size,
+  color,
 }) => {
+  const out = 1 - (1 - progress) ** 3;
+  const fade = 1 - smoothstep(progress);
+  const box = size * 2.6;
+  return (
+    <svg
+      width={box}
+      height={box}
+      viewBox={`${-box / 2} ${-box / 2} ${box} ${box}`}
+      style={{ position: "absolute", left: at.x - box / 2, top: at.y - box / 2, display: "block" }}
+    >
+      <circle r={size * (0.12 + 0.5 * out)} fill={color} fillOpacity={0.26 * fade} />
+      <circle
+        r={size * (0.2 + 0.9 * out)}
+        fill="none"
+        stroke={color}
+        strokeWidth={size * (0.1 - 0.075 * out)}
+        strokeOpacity={0.95 * fade}
+      />
+    </svg>
+  );
+};
+
+export const Cursor: FC<CursorProps> = ({ state, size = 56, ringColor = COLORS.blueBright }) => {
   const unit = size / VIEWBOX.height;
+  // Closer to the glass while pressed: the shadow tightens under the arrow.
+  const height = Math.max(0, (state.scale - 0.9) / 0.3);
 
   return (
-    <div style={{ position: "absolute", left: 0, top: 0, opacity, pointerEvents: "none" }}>
-      {state.ripples.map((ripple, index) => {
-        const radius = size * (0.2 + 0.75 * EASE.out(ripple.progress));
-        return (
-          <div
-            key={index}
-            style={{
-              position: "absolute",
-              left: ripple.at.x - radius,
-              top: ripple.at.y - radius,
-              width: radius * 2,
-              height: radius * 2,
-              borderRadius: "50%",
-              border: `${Math.max(1, size / 18)}px solid ${rippleColor}`,
-              boxSizing: "border-box",
-              opacity: 0.6 * (1 - ripple.progress) ** 2,
-            }}
-          />
-        );
-      })}
+    <div style={{ position: "absolute", left: 0, top: 0, pointerEvents: "none" }}>
+      {state.ripples.map((ripple, index) => (
+        <ClickRing key={index} at={ripple.at} progress={ripple.progress} size={size} color={ringColor} />
+      ))}
       <svg
         width={VIEWBOX.width * unit}
         height={size}
         viewBox={`0 0 ${VIEWBOX.width} ${VIEWBOX.height}`}
         style={{
           position: "absolute",
-          left: state.position.x - HOTSPOT * unit,
-          top: state.position.y - HOTSPOT * unit,
+          left: state.position.x - HOTSPOT.x * unit,
+          top: state.position.y - HOTSPOT.y * unit,
           overflow: "visible",
-          transform: `scale(${state.scale})`,
-          transformOrigin: `${HOTSPOT * unit}px ${HOTSPOT * unit}px`,
-          filter: `drop-shadow(0 ${size * 0.05}px ${size * 0.07}px rgba(0, 0, 0, 0.30))`,
+          transform: `rotate(${(state.rz ?? 0).toFixed(3)}deg) scale(${state.scale.toFixed(4)})`,
+          transformOrigin: `${HOTSPOT.x * unit}px ${HOTSPOT.y * unit}px`,
+          filter:
+            `drop-shadow(0 ${(1 + 1.5 * height).toFixed(2)}px ${(1 + height).toFixed(2)}px rgba(13, 16, 22, 0.28)) ` +
+            `drop-shadow(0 ${(3 + 7 * height).toFixed(2)}px ${(4 + 6 * height).toFixed(2)}px rgba(13, 16, 22, 0.22))`,
         }}
       >
-        <path
-          d="M2 2 V26.2 L7.7 20.8 L11.5 29.9 L16.2 27.9 L12.4 19.1 H20.2 Z"
-          fill="#0B0B0C"
-          stroke="#FFFFFF"
-          strokeWidth={3}
-          strokeLinejoin="round"
-          paintOrder="stroke"
-        />
+        <path d={ARROW} fill="#0B0B0C" stroke="#FFFFFF" strokeWidth={4.2} strokeLinejoin="round" paintOrder="stroke" />
+        {/* Rounds the ink corners themselves, so the point reads soft rather than spiky. */}
+        <path d={ARROW} fill="#0B0B0C" stroke="#0B0B0C" strokeWidth={0.9} strokeLinejoin="round" />
       </svg>
     </div>
   );
```

## 5. Lane 1 — B1 to B4

### B1 · Intro
| Frames | Change |
|---|---|
| 112–158, 220–266 | A band of light crosses the blue page: 190 px wide, skewed, 34% white. |
| 186–218 | Both headline lines turn on one roll. The new top line rises from behind the block's top edge. No fade. |
| 282–298 | The same roll carries both lines out before the block becomes a card. |

### B2 · Import
| Frames (relative to each record's landing, `L`) | Change |
|---|---|
| L−46 → L−36 | The pill grows out of its lit row. No fade. |
| L−36 | Its export card recoils: 7 px up, 20 px forward, 1.8% larger, 1.1° of tilt. It peaks after 6 frames. |
| L | The paper takes the weight and drops 7 px, then recovers. The pill and ring ride with it. |
| L+3 → L+15 | The pill draws back to its mark and uncovers the citation. |
| L+13 → L+27 | The mark closes and the tick draws in its place. |

### B3 · Explode
| Frames | Change |
|---|---|
| Whole draw | The dot rides the tip of its line. |
| 860, 876 | On landing the dot springs, a ring runs from 9 to 55 px over 30 frames, and the phrase swells 5% and rings down. |

### B4 · Verify
| Frames | Change |
|---|---|
| 1102–1112 | The pointer arrives on `Analyze paper` and grows. The button lifts 3.5% and lightens. |
| 1115–1126 | Press on **1120**: the button dips 8.5% with a 12% white flash, then lets go into the fold. |
| 1152, 1188, 1224, 1260 | The dot pops from 0, the verdict word springs from 0.55 to 1, and a colored glow and ring fire behind it. Rows roll up from under their own top edge. |
| 1288–1310 | Suggestion and chat lines rise from a mask, 14 frames each. The Suggestion line locks at **1302**. |
| 1350–1360 | The pointer arrives on `p. 1`. The chip lifts 7% with a blue tint. |
| 1363–1392 | Press on **1368**: the chip dips 15%, flashes and rebounds. |

Measured plate boxes: `Analyze paper` is `{2402, 249, 212, 56}` with radius 18, and the `p. 1` chip is `{2227, 189, 88, 37}` with radius 9.

### Check by eye
`112 135 189 198 202 206 216 240 290` · `L−40 L−30 L L+6 L+10 L+20` for each record · `858 860 864 870 876 884` · `1104 1112 1118 1120 1122 1127 1140 1152 1156 1190 1262 1271 1292 1302 1360 1368 1372 1376`

### Code

<!-- patch 1 -->
```diff
diff --git a/video/src/beats/B1Intro.tsx b/video/src/beats/B1Intro.tsx
--- a/video/src/beats/B1Intro.tsx
+++ b/video/src/beats/B1Intro.tsx
@@ -116,6 +116,8 @@
       }}
       rx={icon.rx}
       ry={icon.ry}
+      // One pass of light as the block lands, one after it widens.
+      sheen={ramp(frame, 112, 158) + ramp(frame, 220, 266)}
     />
   );
 };
@@ -193,16 +195,24 @@
   </div>
 );
 
-/** Ink line above the block. h1 leaves before h2 arrives, so they never overlap. */
-const TopLine: FC<{
-  readonly text: string;
-  readonly frame: number;
-  readonly inFrame: number;
-  readonly outFrom: number;
-  readonly outTo: number;
-}> = ({ text, frame, inFrame, outFrom, outTo }) => {
-  const out = ramp(frame, outFrom, outTo, smootherstep);
-  if (frame < inFrame || out >= 1) return null;
+/** Lines of the headline turned past: h1 to h2, then h2 out before the block becomes a card. */
+const rollAt = (frame: number): number =>
+  ramp(frame, 186, 218, smootherstep) + ramp(frame, 282, 298, smootherstep);
+
+/**
+ * Ink line above the block. It turns on the same roll as the white text, so the next line rises
+ * from behind the block's top edge. The old one leaves through a soft edge above.
+ */
+const TopLine: FC<{ readonly frame: number }> = ({ frame }) => {
+  const roll = rollAt(frame);
+  if (frame < 84 || roll >= 2) return null;
+
+  // The plane itself rolls and its window counter-moves. Rolling text inside a still, masked
+  // box snaps it to whole pixels, which shows as a jolt at each end of the ease.
+  const top = BLOCK_TEXT.height * roll;
+  const window =
+    `linear-gradient(to bottom, transparent ${top.toFixed(3)}px, #000 ${(top + 44).toFixed(3)}px, ` +
+    `#000 ${(top + BLOCK_TEXT.height).toFixed(3)}px, transparent ${(top + BLOCK_TEXT.height).toFixed(3)}px)`;
 
   return (
     <div
@@ -211,23 +221,25 @@
         left: 0,
         top: 0,
         width: 1920,
-        height: BLOCK_TEXT.height,
-        transform: poseTransform({ x: 0, y: LINE1_CENTER_Y - BLOCK_TEXT.height / 2 - 16 * out }),
-        opacity: 1 - out,
+        height: BLOCK_TEXT.height * 2,
+        maskImage: window,
+        WebkitMaskImage: window,
+        transform: poseTransform({ x: 0, y: LINE1_CENTER_Y - BLOCK_TEXT.height / 2 - top }),
       }}
     >
-      <Words text={text} frame={frame} inFrame={inFrame} color={COLORS.ink} />
+      <Words text={INTRO_COPY.h1Line1} frame={frame} inFrame={84} color={COLORS.ink} />
+      {/* Outside the window until the roll, so it is fully covered while its words rise. */}
+      <Words text={INTRO_COPY.h2Line1} frame={frame} inFrame={140} color={COLORS.ink} />
     </div>
   );
 };
 
 /** White highlight text, clipped to the block and rolling from h1 to h2 inside it. */
 const BlockText: FC<{ readonly frame: number }> = ({ frame }) => {
-  const out = ramp(frame, 286, 298, smootherstep);
-  if (frame < 92 || out >= 1) return null;
+  const roll = rollAt(frame);
+  if (frame < 92 || roll >= 2) return null;
 
   const doc = blueDocAt(frame);
-  const roll = ramp(frame, 186, 218, smootherstep);
   const insetX = Math.max(0, (BLOCK_TEXT.width - doc.width) / 2);
   const insetY = Math.max(0, (BLOCK_TEXT.height - doc.height) / 2);
   // While the block is still growing into its h1 width, the text shrinks with it so no glyph
@@ -248,7 +260,6 @@
           z: doc.z + 0.5,
         }),
         clipPath: `inset(${insetY.toFixed(3)}px ${insetX.toFixed(3)}px round ${doc.radius.toFixed(3)}px)`,
-        opacity: 1 - out,
       }}
     >
       <div
@@ -256,7 +267,7 @@
           transformOrigin: `50% ${BLOCK_TEXT.height / 2}px`,
           transform: poseTransform({
             x: 0,
-            y: (-BLOCK_TEXT.height * roll - 16 * out) * fit,
+            y: -BLOCK_TEXT.height * roll * fit,
             scale: fit,
           }),
         }}
@@ -275,8 +286,7 @@
     <Wordmark frame={frame} />
     <IntroIcon frame={frame} />
     <IntroPage frame={frame} />
-    <TopLine text={INTRO_COPY.h1Line1} frame={frame} inFrame={84} outFrom={172} outTo={186} />
-    <TopLine text={INTRO_COPY.h2Line1} frame={frame} inFrame={192} outFrom={286} outTo={298} />
+    <TopLine frame={frame} />
     <BlockText frame={frame} />
   </>
 );
diff --git a/video/src/beats/B2Import.tsx b/video/src/beats/B2Import.tsx
--- a/video/src/beats/B2Import.tsx
+++ b/video/src/beats/B2Import.tsx
@@ -56,6 +56,10 @@
  */
 const EXPORT_REST = { x: [588, 960, 1332], top: 852, scale: 0.8 } as const;
 
+/** A shove that peaks at 1 six frames in and is gone by 44: recoil and landing weight. */
+const shove = (t: number): number =>
+  t <= 0 ? 0 : (t / 6) * Math.exp(1 - t / 6) * (1 - ramp(t, 24, 44));
+
 function deckPose(frame: number, index: number, slot: DeckSlot, doc: BlueDocState) {
   const fan = ramp(frame, 318, 348, glide);
   const flip = ramp(frame, 318 + index * 6, 348 + index * 6, smootherstep);
@@ -66,16 +70,21 @@
     : ramp(frame, 548 + index * 4, 592 + index * 4, smootherstep);
   const back = ramp(frame, 436, 456, smootherstep);
   const rest = isFolder ? 0 : ramp(frame, 432 + index * 3, 470 + index * 3, glide);
+  // Each record that launches kicks its export up toward the viewer.
+  const kick = RECORD_SOURCES.reduce(
+    (sum, record, i) => sum + (record.kind === slot.kind ? shove(frame - (landAt(i) - 36)) : 0),
+    0,
+  );
   const restY = EXPORT_REST.top + (SOURCE_CARD.height / 2) * EXPORT_REST.scale;
 
   return {
     cx: lerp(doc.cx + slot.dx * fan, EXPORT_REST.x[index] ?? doc.cx, rest),
-    cy: lerp(doc.cy + slot.dy * fan, restY, rest) + (isFolder ? 760 : 300) * drop,
-    scale: lerp(1, EXPORT_REST.scale, rest),
+    cy: lerp(doc.cy + slot.dy * fan, restY, rest) + (isFolder ? 760 : 300) * drop - 7 * kick,
+    scale: lerp(1, EXPORT_REST.scale, rest) * (1 + 0.018 * kick),
     // Stacked 0.6 px apart, lifted toward the viewer while turning over.
-    z: doc.z - 0.6 * index + 160 * Math.sin(Math.PI * flip) - 30 * back,
+    z: doc.z - 0.6 * index + 160 * Math.sin(Math.PI * flip) - 30 * back + 20 * kick,
     ry: 180 * (1 - flip),
-    rz: slot.rz * fan * (1 - rest),
+    rz: slot.rz * fan * (1 - rest) + (index === 1 ? 1.1 : -1.1) * kick,
     flip,
     drop,
   };
@@ -235,14 +244,21 @@
 };
 
 const checkAt = (frame: number, index: number): number =>
-  ramp(frame, landAt(index) + 8, landAt(index) + 24);
+  ramp(frame, landAt(index) + 13, landAt(index) + 27);
+
+/** The paper takes the weight of its record: down 7 px and back. The pill and ring ride along. */
+const seatAt = (frame: number, index: number): number => 7 * shove(frame - landAt(index));
 
 const FlyingRecord: FC<{ readonly frame: number; readonly index: number }> = ({ frame, index }) => {
   const land = landAt(index);
   const record = RECORD_SOURCES[index];
   const slot = FOLDER_SLOTS[index];
-  const opacity = ramp(frame, land - 44, land - 34) * (1 - ramp(frame, land + 6, land + 15));
-  if (!record || !slot || opacity <= 0) return null;
+  // Grows out of its lit row while the row is still, so it needs no fade.
+  const born = ramp(frame, land - 46, land - 36);
+  // The capsule draws back to its mark, uncovering the citation, and the mark turns into the tick.
+  const retract = ramp(frame, land + 3, land + 15);
+  const close = 1 - ramp(frame, land + 13, land + 20);
+  if (!record || !slot || born <= 0 || close <= 0) return null;
   const pose = recordPose(frame, index);
 
   return (
@@ -256,17 +272,17 @@
         transformOrigin: "50% 50%",
         transform: poseTransform({
           x: pose.cx - RECORD_PILL.width / 2,
-          y: pose.cy - RECORD_PILL.height / 2,
+          y: pose.cy - RECORD_PILL.height / 2 + seatAt(frame, index),
           z: pose.z,
-          scale: pose.scale,
+          scale: pose.scale * born,
         }),
-        opacity,
       }}
     >
       <RecordPill
         record={record}
         citation={slot.paper.citation}
-        detail={1 - ramp(frame, land + 1, land + 8)}
+        retract={retract}
+        close={close}
       />
     </div>
   );
@@ -292,7 +308,7 @@
         transformOrigin: "50% 50%",
         transform: poseTransform({
           x: (ROW_X[index] ?? ROW_X[0]) - width / 2 - pad,
-          y: FOOT_Y - foot / 2 - pad,
+          y: FOOT_Y - foot / 2 - pad + seatAt(frame, index),
           z: 2,
         }),
         opacity: Math.min(1, u * 5) * (1 - u),
@@ -324,7 +340,7 @@
 
   return {
     cx: lerp(from.x, ROW_X[index] ?? ROW_X[0], u),
-    cy: lerp(from.y, ROW_Y, u) - 80 * arc,
+    cy: lerp(from.y, ROW_Y, u) - 80 * arc + seatAt(frame, index),
     scale: lerp(FOLDER_PAPER_SCALE, 1, u),
     ry: from.ry,
     rz: from.rz * (1 - u),
diff --git a/video/src/beats/B3Explode.tsx b/video/src/beats/B3Explode.tsx
--- a/video/src/beats/B3Explode.tsx
+++ b/video/src/beats/B3Explode.tsx
@@ -6,6 +6,7 @@
  */
 import { Fragment, type FC } from "react";
 
+import { popIn } from "../components/Cursor";
 import { HERO_PAGE_SHADOW } from "../components/PaperCard";
 import { appCameraAt } from "../lib/handoffs";
 import { lerp, ramp, smootherstep } from "../lib/motion";
@@ -43,11 +44,11 @@
 const PHRASE_PAD = { x: 14, y: 9 } as const;
 
 /** Card box and pose of a phrase. At `e = 0` it is the bare flag on its own pixels. */
-function phraseAt({ id, cx, cy }: Phrase, e: number) {
+function phraseAt({ id, cx, cy }: Phrase, e: number, bump = 0) {
   const flag = KEYWORD_FLAGS[id];
   const width = flag.width + 2 * PHRASE_PAD.x * e;
   const height = flag.height + 2 * PHRASE_PAD.y * e;
-  const scale = 1 + (PHRASE_SCALE - 1) * e;
+  const scale = (1 + (PHRASE_SCALE - 1) * e) * (1 + 0.05 * bump);
   const centerX = lerp(flag.x + flag.width / 2, cx, e);
   const centerY = lerp(flag.y + flag.height / 2, cy, e);
   return {
@@ -72,13 +73,14 @@
 };
 
 /** One highlighted phrase, lifted off the page and magnified on its own white card. */
-const PhraseCard: FC<{ readonly phrase: Phrase; readonly e: number; readonly link: number }> = ({
+const PhraseCard: FC<{ readonly phrase: Phrase; readonly e: number; readonly link: number; readonly bump: number }> = ({
   phrase,
   e,
   link,
+  bump,
 }) => {
   const flag = KEYWORD_FLAGS[phrase.id];
-  const { width, height, pose } = phraseAt(phrase, e);
+  const { width, height, pose } = phraseAt(phrase, e, bump);
   const inset = { x: PHRASE_PAD.x * e, y: PHRASE_PAD.y * e };
   const radius = 6 + 4 * e;
 
@@ -110,7 +112,7 @@
           position: "absolute",
           inset: 0,
           borderRadius: radius,
-          boxShadow: `inset 0 0 0 2px ${phrase.rim}`,
+          boxShadow: `inset 0 0 0 ${(2 + 1.6 * Math.max(0, bump)).toFixed(3)}px ${phrase.rim}`,
           opacity: e * (0.45 + 0.55 * link),
         }}
       />
@@ -144,6 +146,25 @@
       background={color}
     />
   ) : null;
+
+/** One ring off the phrase's edge as its dot lands. */
+const LandingRing: FC<{ readonly at: Vec3; readonly color: string; readonly u: number }> = ({ at, color, u }) => {
+  if (u <= 0 || u >= 1) return null;
+  const size = 120;
+  return (
+    <Plane
+      width={size}
+      height={size}
+      pose={{ x: at.x - size / 2, y: at.y - size / 2, z: at.z + 1 }}
+      transformOrigin="50% 50%"
+      opacity={0.85 * (1 - u)}
+    >
+      <svg width={size} height={size} style={{ display: "block" }}>
+        <circle cx={size / 2} cy={size / 2} r={9 + 46 * u} fill="none" stroke={color} strokeWidth={5 - 3.8 * u} />
+      </svg>
+    </Plane>
+  );
+};
 
 export const B3Explode: FC<{ readonly frame: number }> = ({ frame }) => {
   // Four separate controls. Merging any two makes the closed window flash at f732.
@@ -167,18 +188,29 @@
   const letGo = 1 - ramp(frame, 916, 936);
   const links = LINKS.flatMap(({ phrase, draw, ...link }) => {
     if (!phrase) return [];
-    const card = phraseAt(phrase, e);
+    const land = draw + DRAW_FRAMES;
+    // The phrase takes the hit: one push that rings down as the dot lands on its edge.
+    const bump = frame < land ? 0 : Math.sin((2 * Math.PI * (frame - land)) / 16) * Math.exp((land - frame) / 6);
+    const card = phraseAt(phrase, e, bump * letGo);
+    const from: Vec3 = { x: panel.x - 10, y: panel.y + link.rowY, z: panel.z - 8 };
+    const to: Vec3 = { x: card.right, y: card.centerY, z: card.pose.z + 4 };
+    const progress = ramp(frame, draw, land) * letGo;
     return {
       ...link,
       color: phrase.rim,
       phraseId: phrase.id,
-      progress: ramp(frame, draw, draw + DRAW_FRAMES) * letGo,
+      progress,
+      bump: bump * letGo,
+      /** The dot rides the tip of its line all the way across. */
+      tip: { x: lerp(from.x, to.x, progress), y: lerp(from.y, to.y, progress), z: lerp(from.z, to.z, progress) } satisfies Vec3,
+      tipScale: 0.8 * Math.min(1, progress * 10) + (frame < land ? 0 : 0.35 * popIn(frame, land - 1, 5, 14)) * letGo,
+      wave: ramp(frame, land, land + 30, (t) => 1 - (1 - t) ** 3),
       /** The row lights first, then the phrase as the line reaches it. */
       row: ramp(frame, draw - 6, draw + 12) * letGo,
       hit: ramp(frame, draw + DRAW_FRAMES - 10, draw + DRAW_FRAMES) * letGo,
       pulse: Math.sin(Math.PI * ramp(frame, draw - 6, draw + 40)),
-      from: { x: panel.x - 10, y: panel.y + link.rowY, z: panel.z - 8 } satisfies Vec3,
-      to: { x: card.right, y: card.centerY, z: card.pose.z + 4 } satisfies Vec3,
+      from,
+      to,
     };
   });
 
@@ -206,6 +238,7 @@
               phrase={phrase}
               e={e}
               link={links.find((link) => link.phraseId === phrase.id)?.hit ?? 0}
+              bump={links.find((link) => link.phraseId === phrase.id)?.bump ?? 0}
             />
           ))
         : null}
@@ -258,10 +291,11 @@
         Each criterion reaches for its phrase. Mounted last: Chrome's BSP splits later planes by
         earlier ones, so a tilted line can never cut the card or a phrase.
       */}
-      {links.map(({ id, from, to, color, row, hit }) => (
+      {links.map(({ id, from, to, tip, tipScale, wave, color, row }) => (
         <Fragment key={id}>
           <AnchorDot at={from} color={color} u={row} />
-          <AnchorDot at={to} color={color} u={hit} />
+          <AnchorDot at={tip} color={color} u={tipScale} />
+          <LandingRing at={to} color={color} u={wave} />
         </Fragment>
       ))}
       {links.map(({ id, from, to, color, progress }) => (
diff --git a/video/src/beats/B4Verify.tsx b/video/src/beats/B4Verify.tsx
--- a/video/src/beats/B4Verify.tsx
+++ b/video/src/beats/B4Verify.tsx
@@ -6,16 +6,13 @@
  */
 import type { FC } from "react";
 
-import { Cursor } from "../components/Cursor";
+import { Cursor, cursorFeel, type CursorFeel, type HoverWindow } from "../components/Cursor";
 import { VerdictRows } from "../components/VerdictRows";
 import { appCameraAt, type AppCameraState } from "../lib/handoffs";
 import {
   glide,
-  interpolateCursor,
   poseTransform,
   ramp,
-  type CursorScript,
-  type CursorState,
   type Point,
 } from "../lib/motion";
 import { COLORS, FONTS } from "../lib/tokens";
@@ -35,13 +32,11 @@
 const ENTRY: Point = { x: 1760, y: 1160 };
 const REST: Point = { x: 1580, y: 720 };
 
-const CLICKS: CursorScript = {
-  start: { x: 0, y: 0 },
-  actions: [
-    { kind: "click", frame: 1120 },
-    { kind: "click", frame: 1368 },
-  ],
-};
+/** The pointer swells as it lands on a target. The chip never lets go: the pan carries it off. */
+const HOVERS: readonly HoverWindow[] = [
+  { enter: 1102, arrive: 1112, leave: 1130, gone: 1142 },
+  { enter: 1350, arrive: 1360, leave: 9000, gone: 9001 },
+];
 
 /** World to screen while the camera is square-on, which it is for all of B4. */
 const project = (camera: AppCameraState, p: Point): Point => ({
@@ -58,34 +53,34 @@
   };
 };
 
-function cursorAt(frame: number, camera: AppCameraState): CursorState {
+function tipAt(frame: number): Point {
+  const camera = appCameraAt(frame);
   const analyze = project(camera, ANALYZE);
   const chip = project(camera, CHIP_P1);
 
   // Targets are re-projected every frame, so an arrived cursor stays fixed to the world.
   let position = travel(ENTRY, analyze, ramp(frame, 1060, 1112, glide), 0.06);
   position = travel(position, REST, ramp(frame, 1130, 1172, glide), 0.05);
-  position = travel(position, chip, ramp(frame, 1318, 1360, glide), 0.06);
-
-  const press = interpolateCursor(frame, VIDEO.fps, CLICKS);
-  const pressedAt = frame < 1318 ? analyze : chip;
-  return {
-    ...press,
-    position,
-    ripples: press.ripples.map((ripple) => ({ ...ripple, at: pressedAt })),
-  };
+  return travel(position, chip, ramp(frame, 1318, 1360, glide), 0.06);
 }
 
+const cursorAt = (frame: number): CursorFeel =>
+  cursorFeel(frame, {
+    at: tipAt,
+    hovers: HOVERS,
+    clicks: [
+      { frame: 1120, at: (f) => project(appCameraAt(f), ANALYZE) },
+      { frame: 1368, at: (f) => project(appCameraAt(f), CHIP_P1) },
+    ],
+  });
+
 /** In front of the verdict labels' 70 px arc, with perspective cancelled out exactly. */
 const CURSOR_Z = 160;
 const CURSOR_SCALE = (2400 - CURSOR_Z) / 2400;
 
-const CursorLayer: FC<{ readonly frame: number; readonly camera: AppCameraState }> = ({
-  frame,
-  camera,
-}) => {
+const CursorLayer: FC<{ readonly frame: number }> = ({ frame }) => {
   if (frame < 1060) return null; // enters from below the frame
-  const state = cursorAt(frame, camera);
+  const state = cursorAt(frame);
   if (state.position.x > VIDEO.width + 60) return null; // left with the panel during the pan
 
   return (
@@ -105,7 +100,7 @@
         }),
       }}
     >
-      <Cursor state={state} size={44} />
+      <Cursor state={state} size={56} />
     </div>
   );
 };
@@ -157,7 +152,7 @@
         {chrome ? <VerdictRows frame={frame} /> : null}
       </AppWorld>
       <SampleCaption frame={frame} />
-      <CursorLayer frame={frame} camera={camera} />
+      <CursorLayer frame={frame} />
     </>
   );
 };
diff --git a/video/src/components/BlueDoc.tsx b/video/src/components/BlueDoc.tsx
--- a/video/src/components/BlueDoc.tsx
+++ b/video/src/components/BlueDoc.tsx
@@ -21,6 +21,8 @@
   readonly rz?: number;
   readonly opacity?: number;
   readonly backfaceHidden?: boolean;
+  /** 0 to 1: a band of light crossing the page. Outside the page at both ends, so it never fades. */
+  readonly sheen?: number;
 }> = ({
   state,
   idPrefix = "bdoc",
@@ -29,7 +31,9 @@
   rz = 0,
   opacity = 1,
   backfaceHidden = false,
+  sheen: sheenIn = 0,
 }) => {
+  const sheen = sheenIn % 1;
   const { cx, cy, z, width, height, radius, linesOpacity } = state;
   const x0 = (CANVAS_W - width) / 2;
   const y0 = (CANVAS_H - height) / 2;
@@ -38,6 +42,9 @@
   const line1W = width * 0.41;
   const line2W = width * 0.66;
   const line3W = width * 0.52;
+  const band = 190;
+  const lean = height * 0.45;
+  const bandX = x0 - band - lean + (width + band + lean) * sheen;
 
   return (
     <div
@@ -82,6 +89,14 @@
           <filter id={`${idPrefix}-shadow`} x="-35%" y="-60%" width="170%" height="220%">
             <feDropShadow dx="0" dy="16" stdDeviation="20" floodColor="#0F172A" floodOpacity="0.22" />
           </filter>
+          <linearGradient id={`${idPrefix}-sheen`}>
+            <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0" />
+            <stop offset="55%" stopColor="#FFFFFF" stopOpacity="0.34" />
+            <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
+          </linearGradient>
+          <clipPath id={`${idPrefix}-page`}>
+            <rect x={x0} y={y0} width={width} height={height} rx={radius} ry={radius} />
+          </clipPath>
         </defs>
 
         <rect
@@ -94,6 +109,17 @@
           fill={`url(#${idPrefix}-fill)`}
           filter={`url(#${idPrefix}-shadow)`}
         />
+        {sheen > 0 && sheen < 1 ? (
+          <g clipPath={`url(#${idPrefix}-page)`}>
+            {/* Skewed as a rect, so the gradient leans with it and no edge shows. */}
+            <rect
+              width={band}
+              height={height}
+              fill={`url(#${idPrefix}-sheen)`}
+              transform={`translate(${bandX + lean} ${y0}) skewX(${(-Math.atan(lean / height) * 180) / Math.PI})`}
+            />
+          </g>
+        ) : null}
         <rect
           x={x0 + 1.5}
           y={y0 + 1.5}
diff --git a/video/src/components/SourceCard.tsx b/video/src/components/SourceCard.tsx
--- a/video/src/components/SourceCard.tsx
+++ b/video/src/components/SourceCard.tsx
@@ -1,5 +1,6 @@
 import type { CSSProperties, FC } from "react";
 
+import { poseTransform } from "../lib/motion";
 import { COLORS, FONTS, SHADOWS } from "../lib/tokens";
 import { CITATION_TEXT, FOOT_MARK, LINDHOLM, OTHER_PAPERS, type Paper } from "./PaperCard";
 
@@ -62,71 +63,119 @@
 
 /**
  * One metadata record, lifted out of an export. Its words sit exactly where the same words of
- * `citation` sit in the paper's foot, so when it docks and clears, the author's name stays put.
+ * `citation` sit in the paper's foot. Docked, the capsule retracts leftward to its mark: whatever
+ * it uncovers is already the finished citation, so nothing ever cross-fades.
+ *
+ * Everything is placed inside one box as wide as the citation, so the CSS percentages below find
+ * the mark without measuring any text.
  */
 export const RecordPill: FC<{
   readonly record: RecordSource;
   readonly citation: string;
-  /** Opacity of the year and tag. They leave first, so they never ghost over the citation. */
-  readonly detail?: number;
-}> = ({ record, citation, detail = 1 }) => (
-  <div
-    style={{
-      position: "relative",
-      width: RECORD_PILL.width,
-      height: RECORD_PILL.height,
-      boxSizing: "border-box",
-      borderRadius: RECORD_PILL.height / 2,
-      background: COLORS.white,
-      // Inset, so the border never shifts the text box.
-      boxShadow: `inset 0 0 0 2.5px ${COLORS.blue}, ${SHADOWS.popover}`,
-      display: "flex",
-      alignItems: "center",
-      justifyContent: "center",
-    }}
-  >
-    <div style={{ ...CITATION_TEXT, position: "relative", display: "flex", alignItems: "center" }}>
-      <svg
-        width={FOOT_MARK.size}
-        height={FOOT_MARK.size}
-        viewBox="0 0 24 24"
-        style={{ display: "block", flex: "none", marginRight: FOOT_MARK.gap }}
-      >
-        <rect x="4" y="2" width="16" height="20" rx="3.5" fill={COLORS.blue} />
-        <path
-          d="M 8 8 H 16 M 8 12 H 16 M 8 16 H 13"
-          stroke={COLORS.white}
-          strokeWidth="1.8"
-          strokeLinecap="round"
-        />
-      </svg>
-      {/* Reserves the citation's width; the visible label starts at the same x. */}
-      <span style={{ visibility: "hidden" }}>{citation}</span>
-      <span style={{ position: "absolute", left: FOOT_MARK.size + FOOT_MARK.gap, color: COLORS.ink }}>
-        {record.author} <span style={{ opacity: detail }}>{record.year}</span>
-      </span>
-    </div>
+  /** 0 to 1: the capsule shrinks from full width to a circle around the mark. */
+  readonly retract?: number;
+  /** 1 to 0: that circle closes. */
+  readonly close?: number;
+}> = ({ record, citation, retract = 0, close = 1 }) => {
+  const { width, height } = RECORD_PILL;
+  const ring = height - 2 * (height / 2 - FOOT_MARK.size / 2 - 7);
+  const u = retract;
+  const side = `(100% - ${width}px) / 2`;
+  const left = `calc(${side} * ${1 - u} - ${((ring - FOOT_MARK.size) / 2) * u}px)`;
+  const right = `calc(${side} * ${1 - u} + (100% - ${(ring + FOOT_MARK.size) / 2}px) * ${u})`;
+  const inset = ((height - ring) / 2) * u;
+
+  return (
     <div
       style={{
-        position: "absolute",
-        right: 13,
-        opacity: detail,
-        top: (RECORD_PILL.height - 28) / 2,
-        height: 28,
-        padding: "0 8px",
-        borderRadius: 14,
-        background: "rgba(37, 99, 235, 0.10)",
-        color: COLORS.blue,
-        fontFamily: FONTS.mono,
-        fontSize: 18,
-        fontWeight: 600,
-        lineHeight: "28px",
+        width,
+        height,
+        display: "flex",
+        alignItems: "center",
+        justifyContent: "center",
       }}
     >
-      {record.tag}
+      <div
+        style={{
+          ...CITATION_TEXT,
+          position: "relative",
+          height,
+          display: "flex",
+          alignItems: "center",
+          transformOrigin: `${FOOT_MARK.size / 2}px 50%`,
+          transform: poseTransform({ x: 0, y: 0, scale: close }),
+        }}
+      >
+        {/* Sizes the box. */}
+        <span style={{ visibility: "hidden", marginLeft: FOOT_MARK.size + FOOT_MARK.gap }}>{citation}</span>
+        <div
+          style={{
+            position: "absolute",
+            left,
+            right,
+            top: inset,
+            bottom: inset,
+            borderRadius: height / 2,
+            background: COLORS.white,
+            boxShadow: SHADOWS.popover,
+          }}
+        />
+        {/* Words, cut off by the capsule's own right end. */}
+        <div style={{ position: "absolute", inset: 0, clipPath: `inset(0px ${right} 0px -40px)` }}>
+          <span
+            style={{
+              position: "absolute",
+              left: FOOT_MARK.size + FOOT_MARK.gap,
+              lineHeight: `${height}px`,
+              color: COLORS.ink,
+            }}
+          >
+            {record.author} {record.year}
+          </span>
+          <div
+            style={{
+              position: "absolute",
+              right: `calc(${side} + 13px)`,
+              top: (height - 28) / 2,
+              height: 28,
+              padding: "0 8px",
+              borderRadius: 14,
+              background: "rgba(37, 99, 235, 0.10)",
+              color: COLORS.blue,
+              fontFamily: FONTS.mono,
+              fontSize: 18,
+              fontWeight: 600,
+              letterSpacing: 0,
+              lineHeight: "28px",
+            }}
+          >
+            {record.tag}
+          </div>
+        </div>
+        <div
+          style={{
+            position: "absolute",
+            left,
+            right,
+            top: inset,
+            bottom: inset,
+            borderRadius: height / 2,
+            boxShadow: `inset 0 0 0 2.5px ${COLORS.blue}`,
+          }}
+        />
+        <svg
+          width={FOOT_MARK.size}
+          height={FOOT_MARK.size}
+          viewBox="0 0 24 24"
+          style={{ position: "absolute", left: 0, top: (height - FOOT_MARK.size) / 2, display: "block" }}
+        >
+          <rect x="4" y="2" width="16" height="20" rx="3.5" fill={COLORS.blue} />
+          <path d="M 8 8 H 16 M 8 12 H 16 M 8 16 H 13" stroke={COLORS.white} strokeWidth="1.8" strokeLinecap="round" />
+        </svg>
+      </div>
     </div>
-  </div>
-);
+  );
+};
 
 // ---------------------------------------------------------------------------
 // Folder geometry (card-local px)
diff --git a/video/src/components/VerdictRows.tsx b/video/src/components/VerdictRows.tsx
--- a/video/src/components/VerdictRows.tsx
+++ b/video/src/components/VerdictRows.tsx
@@ -11,8 +11,9 @@
 import { Fragment, type FC } from "react";
 
 import { glide, lerp, ramp } from "../lib/motion";
+import { hoverAt, popIn, pressAt, type HoverWindow } from "./Cursor";
 import { PLATE_FILES, REGIONS, type Box } from "../lib/plates";
-import { SHADOWS } from "../lib/tokens";
+import { APP_THEME, COLORS, SHADOWS } from "../lib/tokens";
 import { Plane } from "../three/Plane";
 import { panelClip } from "../three/PageStrip";
 
@@ -21,19 +22,19 @@
 /** The panel's flat fill, measured from P01 and P08. */
 const PANEL_FILL = "#F1F2F3";
 
-const ANALYZE_CLICK = 1120;
 const FOLD_START = 1126;
 const FOLD_END = 1146;
 /** All four rows have landed and the camera is still zooming. */
 const PLATE_CHANGE = 1270;
-const SETTLED = 1310;
-const CHIP_CLICK = 1368;
 
 /** Travelling label: the P08 box it lands in, and where P01's larger glyphs sit inside it. */
 interface VerdictRow {
   readonly id: string;
   readonly lift: number;
   readonly land: number;
+  readonly met: boolean;
+  /** Tight box of the verdict word on P08, for the pop. */
+  readonly word: { readonly x: number; readonly width: number };
   /** P01 crop holding the row's dot, description, "Not judged" and divider. */
   readonly block: Box;
   /** P01 label crop. */
@@ -56,6 +57,8 @@
     id: "population",
     lift: 1132, // waits for the header to start folding; the other rows travel for 30 frames
     land: 1152,
+    met: false,
+    word: { x: 2766, width: 85 },
     block: { x: 2150, y: 476, width: 716, height: 152 },
     label: { x: 2190, y: 486, width: 380, height: 33 },
     home: home(272),
@@ -65,6 +68,8 @@
     id: "rct",
     lift: 1158,
     land: 1188,
+    met: true,
+    word: { x: 2811, width: 40 },
     block: { x: 2150, y: 642, width: 716, height: 152 },
     label: { x: 2190, y: 652, width: 380, height: 33 },
     home: home(333),
@@ -74,6 +79,8 @@
     id: "telehealth",
     lift: 1194,
     land: 1224,
+    met: true,
+    word: { x: 2811, width: 40 },
     block: { x: 2150, y: 808, width: 716, height: 118 },
     label: { x: 2190, y: 818, width: 380, height: 33 },
     home: home(394),
@@ -83,6 +90,8 @@
     id: "scale",
     lift: 1230,
     land: 1260,
+    met: true,
+    word: { x: 2811, width: 40 },
     block: { x: 2150, y: 940, width: 716, height: 124 },
     label: { x: 2190, y: 950, width: 380, height: 33 },
     home: home(455),
@@ -90,12 +99,25 @@
   },
 ];
 
-const TABS: Box = { x: 2140, y: 0, width: 738, height: 96 };
+/** Stops short of the window's rounded corner, which it would otherwise square off. */
+const TABS: Box = { x: 2140, y: 0, width: 710, height: 96 };
 /** Only as wide as its content, so the flap stays inside the panel as it swings forward. */
 const HEADER: Box = { x: 2388, y: 180, width: 240, height: 204 };
 const SUGGESTION: Box = { x: 2150, y: 100, width: 716, height: 136 };
 const CHAT: Box = { x: 2150, y: 520, width: 716, height: 310 };
 
+/** The text lines of both blocks on P08. "Suggestion: Exclude" locks on the f1302 chord. */
+const LINES = [
+  { y: 104, height: 42, start: 1288 },
+  { y: 146, height: 41, start: 1291 },
+  { y: 187, height: 45, start: 1294 },
+  { y: 566, height: 84, start: 1290 },
+  { y: 666, height: 40, start: 1292 },
+  { y: 706, height: 40, start: 1294 },
+  { y: 746, height: 40, start: 1295 },
+  { y: 786, height: 40, start: 1296 },
+] as const;
+
 /**
  * Clip that shows only `box` of a panel-sized layer. A plain rectangle on purpose: a polygon is
  * drawn through a mask, which changes the weight of the text under it.
@@ -163,22 +185,97 @@
   />
 );
 
-/** Down into the click, then back to rest before anything else moves. */
-const pressScale = (frame: number, click: number, release: number): number =>
-  1 - 0.03 * (ramp(frame, click - 5, click) - ramp(frame, click, click + release));
+interface Pressed {
+  readonly src: string;
+  /** Exact button edges on the plate, measured; one px off leaves a sliver beside the crop. */
+  readonly box: Box;
+  readonly radius: number;
+  readonly hover: HoverWindow;
+  readonly click: number;
+  /** Release ring-down. Must be over before anything else moves this piece. */
+  readonly tau: number;
+  /** Tint laid over the button: strength at full hover, and the extra flash on the click. */
+  readonly tint: string;
+  readonly hoverTint: number;
+  readonly flash: number;
+  readonly grow: number;
+  readonly dip: number;
+}
 
-/** A real button crop dipping over a cover of the panel's own fill. */
-const Pressable: FC<{ readonly src: string; readonly box: Box; readonly scale: number }> = ({
-  src,
-  box,
-  scale,
-}) =>
-  scale >= 1 ? null : (
+const ANALYZE: Pressed = {
+  src: PLATE_FILES.p01,
+  box: { x: 2402, y: 249, width: 212, height: 56 },
+  radius: 18,
+  // Back at rest on f1126, when the header it belongs to folds away.
+  hover: { enter: 1104, arrive: 1112, leave: 1120, gone: FOLD_START },
+  click: 1120,
+  tau: 1.5,
+  tint: "#FFFFFF",
+  hoverTint: 0.16,
+  flash: 0.12,
+  grow: 0.035,
+  dip: 0.085,
+};
+
+const CHIP: Pressed = {
+  src: PLATE_FILES.p08,
+  box: { x: 2227, y: 189, width: 88, height: 37 },
+  radius: 9,
+  hover: { enter: 1352, arrive: 1360, leave: 1376, gone: 1392 },
+  click: 1368,
+  tau: 4,
+  tint: COLORS.blue,
+  hoverTint: 0.14,
+  flash: 0.16,
+  grow: 0.07,
+  dip: 0.15,
+};
+
+const BUTTON_SHADOW = "0 2px 4px rgba(13, 16, 22, 0.16), 0 8px 18px rgba(13, 16, 22, 0.22)";
+
+/** A real button crop: it rises and tints under the pointer, then is pushed in by the click. */
+const Pressable: FC<{ readonly frame: number; readonly button: Pressed }> = ({ frame, button }) => {
+  const { src, box, radius, hover: window, click, tau, tint, hoverTint, flash, grow, dip } = button;
+  if (frame <= window.enter || frame >= window.gone) return null; // the plate's own pixels
+  const hover = hoverAt(frame, window);
+  const press = pressAt(frame, click, tau, tau * 4);
+  const scale = 1 + grow * hover - dip * press;
+  const lit = hoverTint * hover + (frame >= click ? flash * (1 - ramp(frame, click, click + 6)) : 0);
+  // Pushed flat against the panel, a button has no shadow left.
+  const raised = Math.max(0, Math.min(1, hover - press));
+  const pad = 4;
+  const at = {
+    position: "absolute",
+    left: box.x - panel.x,
+    top: box.y - panel.y,
+    width: box.width,
+    height: box.height,
+    borderRadius: radius,
+  } as const;
+
+  return (
     <>
-      <Cover box={box} layer={LAYER.pressCover} />
-      <PanelCrop src={src} box={box} layer={LAYER.press} scale={scale} />
+      <Cover
+        box={{ x: box.x - pad, y: box.y - pad, width: box.width + 2 * pad, height: box.height + 2 * pad }}
+        layer={LAYER.pressCover}
+      />
+      {/* One panel-sized plane, so its glyphs sample exactly like the plate's. The rounding is a
+          2D child: Chrome ignores `round` in a clip-path on a layer this size. */}
+      <Plane
+        width={panel.width}
+        height={panel.height}
+        pose={{ x: panel.x, y: panel.y, z: layerZ(LAYER.press), scale }}
+        transformOrigin={`${at.left + box.width / 2}px ${at.top + box.height / 2}px`}
+      >
+        <div style={{ ...at, boxShadow: BUTTON_SHADOW, opacity: raised }} />
+        <div style={{ ...at, overflow: "hidden" }}>
+          <Plane plateSrc={src} pose={{ x: -box.x, y: -box.y }} />
+          <div style={{ position: "absolute", inset: 0, background: tint, opacity: lit }} />
+        </div>
+      </Plane>
     </>
   );
+};
 
 /** f1126..1270, over P01: the header is gone, tabs change, rows leave and verdicts lock in. */
 const JudgingLayers: FC<{ readonly frame: number }> = ({ frame }) => (
@@ -192,39 +289,49 @@
     />
     {ROWS.map((row) => {
       const { id, lift, land, home: slot } = row;
+      const pop = popIn(frame, land - 4);
       if (frame < lift) return null; // still the plate's own pixels
       const leave = ramp(frame, lift, lift + 14);
-      const lock = ramp(frame, land - 10, land);
+      const lock = ramp(frame, land - 10, land - 2);
       return (
         <Fragment key={id}>
           <Cover box={row.block} />
           {leave < 1
             ? rowWithoutLabel(row).map((box) => (
+                // Rolls up under its own top edge, like a row folding shut.
                 <PanelCrop
                   key={`${box.x}-${box.y}`}
                   src={PLATE_FILES.p01}
-                  box={box}
-                  dy={-8 * leave}
-                  opacity={1 - leave}
+                  box={{ ...box, y: box.y + box.height * leave, height: box.height * (1 - leave) }}
+                  dy={-box.height * leave}
                 />
               ))
             : null}
           {lock > 0 ? (
             <>
+              {/* The chevron opens with the row; the dot and the verdict pop on the beat. */}
               <PanelCrop
                 src={PLATE_FILES.p08}
-                box={{ x: 2164, y: slot.y, width: slot.x - 2164, height: slot.height }}
+                box={{ x: 2164, y: slot.y, width: 34 * lock, height: slot.height }}
                 layer={LAYER.fresh}
-                dx={-10 * (1 - lock)}
-                opacity={lock}
               />
-              <PanelCrop
-                src={PLATE_FILES.p08}
-                box={{ x: 2756, y: slot.y, width: 104, height: slot.height }}
-                layer={LAYER.fresh}
-                dx={14 * (1 - lock)}
-                opacity={lock}
-              />
+              {pop > 0 ? (
+                <>
+                  <PanelCrop
+                    src={PLATE_FILES.p08}
+                    box={{ x: 2200, y: slot.y + 3, width: 22, height: 22 }}
+                    layer={LAYER.fresh}
+                    scale={pop}
+                  />
+                  <PanelCrop
+                    src={PLATE_FILES.p08}
+                    box={{ x: row.word.x - 6, y: slot.y, width: row.word.width + 12, height: slot.height }}
+                    layer={LAYER.fresh}
+                    scale={lerp(0.55, 1, pop)}
+                    opacity={ramp(frame, land - 4, land - 1)}
+                  />
+                </>
+              ) : null}
             </>
           ) : null}
         </Fragment>
@@ -233,20 +340,63 @@
   </>
 );
 
+/** One soft pill behind each verdict word, and one ring off its dot, as it lands. */
+const VerdictGlow: FC<{ readonly frame: number; readonly row: VerdictRow }> = ({ frame, row }) => {
+  const u = ramp(frame, row.land - 3, row.land + 25, (t) => 1 - (1 - t) ** 3);
+  if (u <= 0 || u >= 1) return null;
+  const { word, home: slot, met } = row;
+  const color = met ? COLORS.greenLight : COLORS.redLight;
+  const pill = { width: word.width + 28, height: 34 };
+  const ring = 64;
+
+  return (
+    <>
+      <Plane
+        width={pill.width}
+        height={pill.height}
+        transformOrigin="50% 50%"
+        pose={{
+          x: word.x + word.width / 2 - pill.width / 2,
+          y: slot.y + 15 - pill.height / 2,
+          z: layerZ(LAYER.press),
+          scale: lerp(0.7, 1.06, u),
+        }}
+        borderRadius={pill.height / 2}
+        background={met ? APP_THEME.light.greenSoft : APP_THEME.light.redSoft}
+        opacity={Math.min(1, u * 6) * (1 - u)}
+      />
+      <Plane
+        width={ring}
+        height={ring}
+        transformOrigin="50% 50%"
+        pose={{ x: 2211 - ring / 2, y: slot.y + 14 - ring / 2, z: layerZ(LAYER.press) }}
+        opacity={0.8 * (1 - u)}
+      >
+        <svg width={ring} height={ring} style={{ display: "block" }}>
+          <circle cx={ring / 2} cy={ring / 2} r={7 + 20 * u} fill="none" stroke={color} strokeWidth={3 - 2 * u} />
+        </svg>
+      </Plane>
+    </>
+  );
+};
+
 /** From f1270, over P08: the suggestion and the chat below it rise into their covered places. */
 const SuggestionLayers: FC<{ readonly frame: number }> = ({ frame }) => (
   <>
-    {[
-      { box: SUGGESTION, arrive: ramp(frame, 1290, SETTLED, glide) },
-      { box: CHAT, arrive: ramp(frame, 1293, SETTLED, glide) },
-    ].map(({ box, arrive }) => (
-      <Fragment key={box.y}>
-        <Cover box={box} />
-        {arrive > 0 ? (
-          <PanelCrop src={PLATE_FILES.p08} box={box} dy={14 * (1 - arrive)} opacity={arrive} />
-        ) : null}
-      </Fragment>
-    ))}
+    <Cover box={SUGGESTION} />
+    <Cover box={CHAT} />
+    {LINES.map(({ y, height, start }) => {
+      // Each line rises out of its own baseline: position only, no fade.
+      const u = ramp(frame, start, start + 14, glide);
+      return u > 0 ? (
+        <PanelCrop
+          key={y}
+          src={PLATE_FILES.p08}
+          box={{ x: 2150, y, width: 716, height: height * u }}
+          dy={height * (1 - u)}
+        />
+      ) : null;
+    })}
   </>
 );
 
@@ -315,11 +465,7 @@
     <>
       <PanelPlate src={frame < PLATE_CHANGE ? PLATE_FILES.p01 : PLATE_FILES.p08} />
 
-      <Pressable
-        src={PLATE_FILES.p01}
-        box={REGIONS.analyzeBtn}
-        scale={pressScale(frame, ANALYZE_CLICK, FOLD_START - ANALYZE_CLICK)}
-      />
+      <Pressable frame={frame} button={ANALYZE} />
       {judging ? <JudgingLayers frame={frame} /> : null}
 
       {/* "Not screened yet" flips up on its top edge. It lifts toward the viewer (positive rx):
@@ -344,11 +490,8 @@
         : null}
 
       {frame >= PLATE_CHANGE ? <SuggestionLayers frame={frame} /> : null}
-      <Pressable
-        src={PLATE_FILES.p08}
-        box={REGIONS.chipP1}
-        scale={pressScale(frame, CHIP_CLICK, 8)}
-      />
+      {ROWS.map((row) => <VerdictGlow key={row.id} frame={frame} row={row} />)}
+      <Pressable frame={frame} button={CHIP} />
     </>
   );
 };
```

## 6. Lane 2 — B5

| Frames | Change |
|---|---|
| 1869–1872 | The `U` key travels 8 px into a fixed base with a 10 px lip. It bottoms out on **1872** and is released at 1884. |
| 1871–1879 | Blue floods the cap from its center. A ring leaves the key over 26 frames. |
| 1872 | The page's decision pill changes with a 9% spring, so it reads as a result of the key. |
| 1876, 1886 | Two evidence lines ink in from left to right, 16 frames each. |
| 1954–1993 | The Revealed panel turns over through 180° and its back is the AI 1 card. The faces swap edge-on, share one height (494.5 → 300 px), and darken 16% at the turn. |
| 2010–2040 | The `Differs` strip slides out from behind the pair, already printed. It comes forward only once it is clear of them. |

`TwoAiCards` drops `stripOpen` and `stripOpacity` and gains `strip` and `stripZ`. The f2112 pose is unchanged.

### Check by eye
`1868–1880` every frame · `1890 1898 1954 1965` · `1970–1978` every frame · `1985 1993 1996 2012 2020 2028 2036 2050 2111`

At f1973 and f1974 the card must be a thin sliver. It must never be missing.

### Code

<!-- patch 2 -->
```diff
diff --git a/video/src/beats/B5Judge.tsx b/video/src/beats/B5Judge.tsx
--- a/video/src/beats/B5Judge.tsx
+++ b/video/src/beats/B5Judge.tsx
@@ -1,5 +1,4 @@
 import type { CSSProperties, FC } from "react";
-import { useVideoConfig } from "remotion";
 
 import { HERO_PAGE_SHADOW } from "../components/PaperCard";
 import {
@@ -10,15 +9,8 @@
   twoAiPoseAt,
 } from "../components/TwoAiCards";
 import { appCameraAt } from "../lib/handoffs";
-import {
-  SPRING_BRACKET,
-  glide,
-  lerp,
-  poseTransform,
-  ramp,
-  settle,
-  type Pose,
-} from "../lib/motion";
+import { ringDown } from "../components/Cursor";
+import { glide, lerp, poseTransform, ramp, smootherstep, type Pose } from "../lib/motion";
 import { PAGE_STRIP_TILES, PLATE_FILES, REGIONS, type Box } from "../lib/plates";
 import { APP_THEME, COLORS, FONTS } from "../lib/tokens";
 import { AppWorld } from "../three/AppWorld";
@@ -41,6 +33,11 @@
 /** Keycaps and page leave together, then the panel peels into two at `STACKED`. */
 const EXIT = { start: 1950, end: 1996 } as const;
 const STACKED = 1996;
+/**
+ * The panel turning over into the AI 1 card. An odd number of frames on purpose: edge-on falls
+ * between two frames, so there is never one with no card in it.
+ */
+const FLIP = { start: 1954, end: 1993 } as const;
 
 const exitAt = (frame: number): number => ramp(frame, EXIT.start, EXIT.end, glide);
 
@@ -122,10 +119,48 @@
   return 960 + ((right - 960) * PERSPECTIVE) / (PERSPECTIVE - page.z);
 }
 
+/** Everything P17 changes on the page: two evidence highlights and the decision pill. */
+const EVIDENCE_LINES = [
+  { x: 1060, y: 538, width: 376, height: 28, start: 1876 },
+  { x: 819, y: 626, width: 308, height: 31, start: 1886 },
+] as const;
+const DECISION_PILL: Box = { x: 1160, y: 1680, width: 344, height: 88 };
+
+/**
+ * The page answers the key: the pill swaps on the press and springs, then the highlights are
+ * drawn left to right. Flat children of the page, on the plate's own pixels once they finish.
+ */
+const DecisionInk: FC<{ readonly frame: number }> = ({ frame }) => {
+  if (frame < 1872) return null;
+  const { page1 } = REGIONS;
+  const spring = 1 - 0.09 * ringDown(frame - 1872, 5, 14);
+
+  return (
+    <>
+      <Plane
+        plateSrc={PLATE_FILES.p17}
+        crop={DECISION_PILL}
+        pose={{ x: DECISION_PILL.x - page1.x, y: DECISION_PILL.y - page1.y, scale: spring }}
+        transformOrigin="50% 50%"
+      />
+      {EVIDENCE_LINES.map(({ start, ...box }) => {
+        const u = ramp(frame, start, start + 16);
+        return u > 0 ? (
+          <Plane
+            key={box.y}
+            plateSrc={PLATE_FILES.p17}
+            crop={box}
+            pose={{ x: box.x - page1.x, y: box.y - page1.y }}
+            clipPath={`inset(0 ${((1 - u) * 100).toFixed(3)}% 0 0)`}
+          />
+        ) : null;
+      })}
+    </>
+  );
+};
+
 const MendezPage: FC<{ readonly frame: number }> = ({ frame }) => {
   const page = mendezAt(frame);
-  // Swaps on the key press; only the decision pill and the evidence highlights differ.
-  const revealed = frame >= 1872;
 
   return (
     <>
@@ -140,13 +175,14 @@
         opacity={HERO_PAGE_SHADOW.opacity * ramp(frame, 1752, 1776)}
       />
       <Plane
-        key={revealed ? "p17" : "p16"}
-        plateSrc={revealed ? PLATE_FILES.p17 : PLATE_FILES.p16}
+        plateSrc={PLATE_FILES.p16}
         crop={REGIONS.page1}
         pose={page}
         transformOrigin="50% 50%"
         borderRadius={HERO_PAGE_SHADOW.borderRadius}
-      />
+      >
+        <DecisionInk frame={frame} />
+      </Plane>
     </>
   );
 };
@@ -188,25 +224,29 @@
   // Lifts out of the page, then arcs toward the viewer on its way to the center.
   const z =
     lerp(lerp(-10, PANEL_REST.z, open), 0, go) + 120 * Math.sin(Math.PI * go);
-  const ry = -10 * (1 - open);
 
-  // P17 panel to the AI 1 card: resize, let the old face go, bring the new one in.
-  const morph = ramp(frame, 1956, 1986);
-  const width = lerp(PANEL.width, TWO_AI_CARD.width, morph);
-  const height = lerp(PANEL.height, TWO_AI_CARD.height, morph);
-  // Barely overlapped, so the two sets of text never read on top of each other.
-  const oldFace = 1 - ramp(frame, 1972, 1985);
-  const newFace = ramp(frame, 1982, STACKED);
+  // The panel is a card with AI 1 printed on its back. It turns over like a page, right edge
+  // toward the viewer, and swaps faces while it is edge-on and has no width.
+  const flip = ramp(frame, FLIP.start, FLIP.end, smootherstep);
+  const front = flip < 0.5;
+  const ry = -10 * (1 - open) + (front ? -180 * flip : 180 * (1 - flip));
+  // Both faces scale evenly to one shared height, so nothing is cropped and the edge never jumps.
+  const height = lerp(PANEL.height, TWO_AI_CARD.height, flip);
+  const faceScale = height / (front ? PANEL.height : TWO_AI_CARD.height);
+  // A face loses the light as it turns away from it.
+  const dim = 0.16 * Math.sin(Math.PI * flip);
 
+  const face = front ? PANEL : TWO_AI_CARD;
   const shade = 96 * ramp(frame, 1874, 1912);
   const clip = open < 1 ? { clipPath: drawerClip(edge, centerX, z, ry) } : {};
 
   return (
     <div style={groupStyle({ x: centerX, y: centerY, z, ry })}>
       <Plane
-        width={width}
-        height={height}
-        pose={centered(width, height, -1)}
+        width={face.width}
+        height={face.height}
+        pose={{ ...centered(face.width, face.height, -1), scale: faceScale }}
+        transformOrigin="50% 50%"
         borderRadius={PANEL.radius}
         boxShadow={TWO_AI_SHADOW}
         opacity={ramp(open, 0, 0.3)}
@@ -216,38 +256,29 @@
       {/* Mounted while the blinded cover still hides it completely. */}
       {frame >= 1860 ? (
         <Plane
-          width={width}
-          height={height}
-          pose={centered(width, height, 0)}
+          width={face.width}
+          height={face.height}
+          pose={{ ...centered(face.width, face.height, 0), scale: faceScale }}
           transformOrigin="50% 50%"
           borderRadius={PANEL.radius}
           background={APP_THEME.light.tray}
           backfaceHidden
         >
-          {newFace > 0 ? (
-            <div
-              style={{
-                position: "absolute",
-                left: (width - TWO_AI_CARD.width) / 2,
-                top: (height - TWO_AI_CARD.height) / 2,
-                opacity: newFace,
-              }}
-            >
-              <TwoAiCardFace side={1} />
-            </div>
-          ) : null}
-          {oldFace > 0 ? (
+          {front ? (
             <Plane
               plateSrc={PLATE_FILES.p17}
               crop={PANEL_CROP}
               width={PANEL.width}
               height={PANEL.height}
-              // Narrows with the card, so its right column is never cut off.
-              pose={{ x: 0, y: 0, scale: width / PANEL.width }}
+              pose={{ x: 0, y: 0 }}
               borderRadius={PANEL.radius}
               border={`1px solid ${APP_THEME.light.hairline}`}
-              opacity={oldFace}
             />
+          ) : (
+            <TwoAiCardFace side={1} />
+          )}
+          {dim > 0 ? (
+            <div style={{ position: "absolute", inset: 0, background: COLORS.ink, opacity: dim }} />
           ) : null}
         </Plane>
       ) : null}
@@ -282,12 +313,21 @@
 
 const CAP = 84;
 const KEY_Y = 850;
+/** The U key bottoms out on the f1872 keystroke and is let go at f1884. */
+const STRIKE = { down: 1869, bottom: 1872, up: 1884 } as const;
+/** Height of the cap above its base, and how far it can travel. */
+const KEY_LIP = 10;
+const KEY_TRAVEL = 8;
 
 const DecisionKeys: FC<{ readonly frame: number }> = ({ frame }) => {
-  const { fps } = useVideoConfig();
-  const down = settle(frame - 1872, fps, SPRING_BRACKET, 10);
-  const release = settle(frame - 1886, fps, SPRING_BRACKET, 16);
-  const press = down * (1 - release);
+  // Straight down, held, then a springy return that lifts just past rest.
+  const travel =
+    frame <= STRIKE.up
+      ? ramp(frame, STRIKE.down, STRIKE.bottom, (u) => u * u)
+      : ringDown(frame - STRIKE.up, 4, 14);
+  /** Blue floods the cap from under the finger. */
+  const flood = ramp(frame, STRIKE.bottom - 1, STRIKE.bottom + 7, glide);
+  const pulse = ramp(frame, STRIKE.bottom, STRIKE.bottom + 26, (u) => 1 - (1 - u) ** 3);
   const exit = exitAt(frame);
 
   return (
@@ -296,8 +336,23 @@
         const enter = ramp(frame, 1800 + index * 4, 1826 + index * 4, glide);
         // Starts below the frame.
         const y = KEY_Y + 330 * (1 - enter) + 360 * exit;
-        const chosen = entry.key === "U" && frame >= 1872;
-        const travel = entry.key === "U" ? press : 0;
+        const struck = entry.key === "U";
+        const t = struck ? travel : 0;
+        const blue = struck ? flood : 0;
+        const glyph = (color: string) => (
+          <div
+            style={{
+              position: "absolute",
+              inset: 0,
+              display: "flex",
+              alignItems: "center",
+              justifyContent: "center",
+              color,
+            }}
+          >
+            {entry.key}
+          </div>
+        );
 
         return (
           <div
@@ -312,34 +367,76 @@
               transform: poseTransform({ x: entry.x - 880 * exit, y, z: -160 * exit, rz: -4 * exit }),
             }}
           >
-            <div
-              style={{
-                width: CAP,
-                height: CAP,
-                borderRadius: 18,
-                boxSizing: "border-box",
-                display: "flex",
-                alignItems: "center",
-                justifyContent: "center",
-                background: chosen ? COLORS.blue : COLORS.white,
-                color: chosen ? COLORS.white : COLORS.ink,
-                border: `1.5px solid ${chosen ? COLORS.blue : "rgba(10, 10, 11, 0.12)"}`,
-                boxShadow: `0 ${6 - 4.5 * travel}px 0 ${chosen ? COLORS.blueDeep : "#D9D6CE"}, 0 12px 26px rgba(13, 16, 22, 0.14)`,
-                fontFamily: FONTS.ui,
-                fontSize: 40,
-                fontWeight: 600,
-                transformOrigin: "50% 50%",
-                transform: poseTransform({ x: 0, y: 6 * travel, scale: 1 - 0.04 * travel }),
-              }}
-            >
-              {entry.key}
+            {/* The base stays put on the desk: cap travel plus visible lip is always `KEY_LIP`. */}
+            <div style={{ position: "relative", width: CAP, height: CAP }}>
+              {struck && pulse > 0 && pulse < 1 ? (
+                <div
+                  style={{
+                    position: "absolute",
+                    inset: -30 * pulse,
+                    borderRadius: 18 + 30 * pulse,
+                    border: `${(4 - 3 * pulse).toFixed(3)}px solid ${COLORS.blueBright}`,
+                    opacity: 0.8 * (1 - pulse),
+                  }}
+                />
+              ) : null}
+              <div
+                style={{
+                  position: "absolute",
+                  inset: 0,
+                  borderRadius: 18,
+                  transform: poseTransform({ x: 0, y: KEY_LIP }),
+                  background: `color-mix(in srgb, ${COLORS.blueDeep} ${(100 * blue).toFixed(2)}%, #D3D0C7)`,
+                  boxShadow:
+                    `0 ${(3 - 1.5 * t).toFixed(3)}px ${(6 - 2 * t).toFixed(3)}px rgba(13, 16, 22, 0.16), ` +
+                    `0 ${(14 - 9 * t).toFixed(3)}px ${(28 - 16 * t).toFixed(3)}px rgba(13, 16, 22, 0.16)`,
+                }}
+              />
+              <div
+                style={{
+                  position: "absolute",
+                  inset: 0,
+                  borderRadius: 18,
+                  overflow: "hidden",
+                  background: COLORS.white,
+                  fontFamily: FONTS.ui,
+                  fontSize: 40,
+                  fontWeight: 600,
+                  transform: poseTransform({ x: 0, y: KEY_TRAVEL * t }),
+                }}
+              >
+                {glyph(COLORS.ink)}
+                {blue > 0 ? (
+                  <div
+                    style={{
+                      position: "absolute",
+                      inset: 0,
+                      background: COLORS.blue,
+                      clipPath: `circle(${(22 + 40 * blue).toFixed(3)}px at 50% 50%)`,
+                    }}
+                  >
+                    {glyph(COLORS.white)}
+                  </div>
+                ) : null}
+                {/* Edge, and the dish catching light along its top until the key goes down. */}
+                <div
+                  style={{
+                    position: "absolute",
+                    inset: 0,
+                    borderRadius: 18,
+                    boxShadow:
+                      `inset 0 0 0 1.5px rgba(10, 10, 11, ${(0.12 * (1 - blue)).toFixed(4)}), ` +
+                      `inset 0 2px 0 rgba(255, 255, 255, ${(0.35 * (1 - 0.8 * Math.max(0, t))).toFixed(4)})`,
+                  }}
+                />
+              </div>
             </div>
             <div
               style={{
                 fontFamily: FONTS.ui,
                 fontSize: 30,
                 fontWeight: 600,
-                color: chosen ? COLORS.blue : COLORS.inkSoft,
+                color: `color-mix(in srgb, ${COLORS.blue} ${(100 * blue).toFixed(2)}%, ${COLORS.inkSoft})`,
               }}
             >
               {entry.label}
diff --git a/video/src/components/TwoAiCards.tsx b/video/src/components/TwoAiCards.tsx
--- a/video/src/components/TwoAiCards.tsx
+++ b/video/src/components/TwoAiCards.tsx
@@ -26,8 +26,10 @@
 /** Strip center below the card row, group coordinates. */
 const STRIP_REST_Y = TWO_AI_CARD.height / 2 + 40 + DIFFERS_STRIP.height / 2;
 const STRIP_Z = 60;
-/** Width the strip opens from. */
-const STRIP_SEED_WIDTH = 320;
+/** Where the strip waits: behind both cards, deeper than their tilted inner edges reach. */
+const STRIP_HOME = { y: 20, z: -190 } as const;
+/** First frame at which the parting cards are together wider than the strip. */
+const STRIP_MOUNT = 2012;
 /** AI 2's depth while it is still tucked behind AI 1. */
 const TUCK_Z = -18;
 
@@ -180,9 +182,9 @@
   readonly shadowRight: number;
   /** Strip center below the group center. */
   readonly stripY: number;
-  /** 0 to 1: the strip opening from its center. */
-  readonly stripOpen: number;
-  readonly stripOpacity: number;
+  readonly stripZ: number;
+  /** The strip is mounted only once the cards hide it completely. */
+  readonly strip: boolean;
 }
 
 /**
@@ -200,6 +202,11 @@
     clamp((offsetX - TWO_AI_CARD.width / 2) / (rest.offsetX - TWO_AI_CARD.width / 2), 0, 1),
   );
 
+  // The strip slides out from behind the pair like a drawer, and comes forward only after its
+  // top edge has cleared the cards.
+  const stripY = lerp(STRIP_HOME.y, STRIP_REST_Y, ramp(frame, 2010, 2040, glide));
+  const clear = smootherstep(clamp((stripY - 205) / (STRIP_REST_Y - 205), 0, 1));
+
   return {
     centerY: rest.centerY,
     rx: rest.groupRx * ramp(frame, 1996, 2034),
@@ -208,9 +215,9 @@
     ryRight: rest.ryRight * angle,
     zRight: lerp(TUCK_Z, 0.05, level),
     shadowRight: clamp(offsetX / 300, 0, 1),
-    stripY: STRIP_REST_Y - 24 * (1 - ramp(frame, 2010, 2044, glide)),
-    stripOpen: ramp(frame, 2010, 2044, glide),
-    stripOpacity: ramp(frame, 2010, 2024),
+    stripY,
+    stripZ: lerp(STRIP_HOME.z, STRIP_Z, clear),
+    strip: frame >= STRIP_MOUNT,
   };
 }
 
@@ -238,40 +245,19 @@
   transform: poseTransform(pose),
 });
 
-/** The "Differs" pill widening from its center; fully open it is just its face. */
-const DiffersStrip: FC<{ readonly pose: TwoAiPose }> = ({ pose }) => {
-  const width = lerp(STRIP_SEED_WIDTH, DIFFERS_STRIP.width, pose.stripOpen);
-  // The row arrives once the pill is wide enough to hold most of it.
-  const row = ramp(pose.stripOpen, 0.7, 1);
-
-  return (
-    <Plane
-      width={width}
-      height={DIFFERS_STRIP.height}
-      pose={{ x: -width / 2, y: pose.stripY - DIFFERS_STRIP.height / 2, z: STRIP_Z }}
-      transformOrigin="50% 50%"
-      borderRadius={DIFFERS_STRIP.radius}
-      boxShadow={TWO_AI_SHADOW}
-      opacity={pose.stripOpacity}
-      background={PANEL_FILL}
-      backfaceHidden
-    >
-      {row > 0 ? (
-        <div
-          style={{
-            position: "absolute",
-            left: (width - DIFFERS_STRIP.width) / 2,
-            top: 0,
-            opacity: row,
-          }}
-        >
-          <DiffersStripFace />
-        </div>
-      ) : null}
-      {pose.stripOpen < 1 ? <Rim radius={DIFFERS_STRIP.radius} /> : null}
-    </Plane>
-  );
-};
+const DiffersStrip: FC<{ readonly pose: TwoAiPose }> = ({ pose }) => (
+  <Plane
+    width={DIFFERS_STRIP.width}
+    height={DIFFERS_STRIP.height}
+    pose={{ x: -DIFFERS_STRIP.width / 2, y: pose.stripY - DIFFERS_STRIP.height / 2, z: pose.stripZ }}
+    transformOrigin="50% 50%"
+    borderRadius={DIFFERS_STRIP.radius}
+    boxShadow={TWO_AI_SHADOW}
+    backfaceHidden
+  >
+    <DiffersStripFace />
+  </Plane>
+);
 
 export const TwoAiCards: FC<{ readonly pose: TwoAiPose }> = ({ pose }) => (
   <div style={groupStyle({ x: 960, y: pose.centerY, rx: pose.rx })}>
@@ -289,6 +275,6 @@
         <TwoAiCardFace side={side} />
       </Plane>
     ))}
-    {pose.stripOpacity > 0 ? <DiffersStrip pose={pose} /> : null}
+    {pose.strip ? <DiffersStrip pose={pose} /> : null}
   </div>
 );
```

## 7. Lane 3 — B6 and B7

### B6 · Your AI
| Frames | Change |
|---|---|
| 2112–2140 | Local reaches its final size by f2140, which removes the one-frame jump. The other cards mount hidden underneath and their shadows ramp in by f2164. |
| 2220–2232 | The pointer arrives on Local. The card rises 14 px, comes 30 px forward, grows 4.5% and gains a 3 px blue rim. Its neighbors lean away 1.1°. |
| 2235–2252 | Press on **2240**: the card dips 7.5% with a 14% blue flash, then opens. |
| 2244–2270 | The Local icon travels into the dialog header and turns from blue to ink. The word drops out of the bottom of the card. |
| 2266–2288 | Header and model rows wipe in from the left, staggered by 2 frames. |
| 2422–2448 | **Settings is dismissed like a macOS sheet.** It scales 1 → 0.92, accelerates down 1580 plate px and leaves through the window's lower edge. The 14% scrim lifts at f2422–2444. The real workspace is behind it the whole time. No cross-fade. |

### B7 · Export and end
| Frames | Change |
|---|---|
| 2520–2554 | The deck stands up out of the window from edge-on (88° → 0°). The files stay hidden behind PRISMA, then slide out. No fade. |
| 2587–2620 | `Copy summary` is pressed on **2592**. It dips 9%, a blue ring leaves it, the label rolls to `Copied` as it does in the app, and light crosses it. |
| 2640–2667 | **Files turn over into papers.** The left pair turns right and the right pair turns left, swapping between f2653 and f2654. |
| 2640–2664 | PRISMA shrinks to 30% and falls behind the papers. It unmounts at f2680, once the closed fan covers it. |
| 2645–2686 | The window tumbles backward and lands as the dark squircle. It is dimmed, never see-through. |
| 2695–2720 | The front paper turns over into the blue page and lands on **2720**. |
| 2720–2729 | The whole icon gives 3.5% and springs back. |
| 2772–2812 | One band of light crosses the link button. |

**One change from the brief.** PRISMA tucks behind the papers, not behind the squircle. The tile sits lower and is still turning at that point, so sending PRISMA down to it left a white sliver showing below the fan at f2677.

### Check by eye
`2136–2144` every frame · `2220 2232 2238 2240 2243 2247 2256 2262 2270 2276 2288` · `2420–2449` every third frame · `2520–2534` every frame · `2543 2550 2572 2586 2592 2594 2597 2601 2606 2612` · `2644–2680` every second frame, and every frame for `2651–2658` · `2694–2721` every second frame

### Code

<!-- patch 3 -->
```diff
diff --git a/video/src/beats/B6YourAi.tsx b/video/src/beats/B6YourAi.tsx
--- a/video/src/beats/B6YourAi.tsx
+++ b/video/src/beats/B6YourAi.tsx
@@ -6,7 +6,7 @@
 import type { FC, ReactNode } from "react";
 
 import { CanvasBackdrop } from "../components/CanvasBackdrop";
-import { Cursor } from "../components/Cursor";
+import { Cursor, cursorFeel, hoverAt, pressAt, type CursorFeelScript, type HoverWindow } from "../components/Cursor";
 import { atDepth, FRAME_LAYER, Leaf, MorphRect, PlateImage } from "../components/ExportCard";
 import { ProviderGlyph, type ProviderId } from "../components/ProviderTiles";
 import {
@@ -20,21 +20,18 @@
 } from "../components/TwoAiCards";
 import { DARK_WINDOW_JOIN } from "../lib/handoffs";
 import {
+  EASE,
   glide,
-  interpolateCursor,
   lerp,
   poseTransform,
   ramp,
-  settle,
   smootherstep,
   smoothstep,
-  SPRING_SNAPPY,
-  type CursorScript,
+  type Point,
 } from "../lib/motion";
 import { PLATE_FILES, PLATE_SIZE, REGIONS, type Box } from "../lib/plates";
 import { ZERO_BYTES_COPY } from "../lib/timeline";
 import { APP_THEME, COLORS, FONTS } from "../lib/tokens";
-import { VIDEO } from "../lib/video";
 import { Plane } from "../three/Plane";
 
 const CARD_FILL = APP_THEME.light.card;
@@ -61,6 +58,11 @@
   openrouter: { angle: 17, z: 0.2, delay: 8, exit: 34, label: "OpenRouter" },
 } as const satisfies Record<ProviderId, { angle: number; z: number; delay: number; exit: number; label: string }>;
 
+/** The pointer on Local: it rises to meet it, its neighbours lean away, the click pushes it in. */
+const LOCAL_HOVER: HoverWindow = { enter: 2220, arrive: 2232, leave: 2250, gone: 2264 };
+const LOCAL_CLICK = 2240;
+const hoverLocal = (frame: number): number => hoverAt(frame, LOCAL_HOVER);
+
 interface CardState {
   /** Screen position of the card center. */
   readonly x: number;
@@ -83,13 +85,15 @@
   const open = picked ? ramp(frame, 2244, 2278, smootherstep) : 0;
   const tuck = picked ? ramp(frame, 2248, 2290, smootherstep) : 0;
 
-  const spread = card.angle * sweep + (card.angle / 17) * 0.8 * breathe;
+  const hover = hoverLocal(frame);
+  const yielded = Math.sign(card.angle) * 1.1 * hover;
+  const spread = card.angle * sweep + (card.angle / 17) * 0.8 * breathe + yielded;
   const angle = lerp(spread, card.exit, open);
   const rad = (angle * Math.PI) / 180;
   const radius = FAN.radius - FAN.stackDrop * (1 - sweep);
   return {
     x: PIVOT.x + radius * Math.sin(rad),
-    y: PIVOT.y - radius * Math.cos(rad) - 4 * breathe + 720 * tuck,
+    y: PIVOT.y - radius * Math.cos(rad) - 4 * breathe + 720 * tuck - (picked ? 0 : 14 * hover),
     // Siblings drop behind the growing Local card before it comes down to z 0.
     z: card.z - (picked ? 140 * ramp(frame, 2244, 2254) : 0),
     rx: 0,
@@ -97,10 +101,19 @@
   };
 }
 
-/** Claude and Local arrive from the AI cards; the other three wait in the stack. */
+/** Claude and Local arrive from the AI cards; the other three ride hidden under Local. */
 function cardAt(frame: number, id: ProviderId): CardState {
   const fan = fanCardAt(frame, id);
-  if (id !== "claude" && id !== "local") return fan;
+  if (id !== "claude" && id !== "local") {
+    const local = cardAt(frame, "local");
+    const home = fanCardAt(frame, "local");
+    return {
+      ...fan,
+      x: fan.x + local.x - home.x,
+      y: fan.y + local.y - home.y,
+      rx: local.rx,
+    };
+  }
 
   const join = twoAiPoseAt(frame);
   const move = ramp(frame, 2112, 2150, smootherstep);
@@ -220,8 +233,9 @@
   readonly width: number;
   readonly height: number;
   readonly radius: number;
-}> = ({ id, width, height, radius }) => (
-  <MorphRect width={width} height={height} radius={radius} fill={CARD_FILL}>
+  readonly shadow?: number;
+}> = ({ id, width, height, radius, shadow = 1 }) => (
+  <MorphRect width={width} height={height} radius={radius} fill={CARD_FILL} shadow={shadow}>
     <CardMark id={id} height={height} />
     <CardRim width={width} height={height} radius={radius} />
   </MorphRect>
@@ -240,14 +254,15 @@
   const join = twoAiPoseAt(frame);
   const state = cardAt(frame, id);
   const turn = ramp(frame, 2112, TURNED, smootherstep);
-  const move = ramp(frame, 2112, 2150, smootherstep);
+  // Finished by the f2140 swap to a flat card, which has this exact size.
+  const size = ramp(frame, 2112, TURNED, smootherstep);
   const startRy = side === 1 ? join.ryLeft : join.ryRight;
   // The provider card is on the back, so the AI card ends half a turn round.
   const endRy = side === 1 ? 180 : -180;
 
-  const width = lerp(TWO_AI_CARD.width, PLAYING_CARD.width, move);
-  const height = lerp(TWO_AI_CARD.height, PLAYING_CARD.height, move);
-  const radius = lerp(TWO_AI_CARD.radius, PLAYING_CARD.radius, move);
+  const width = lerp(TWO_AI_CARD.width, PLAYING_CARD.width, size);
+  const height = lerp(TWO_AI_CARD.height, PLAYING_CARD.height, size);
+  const radius = lerp(TWO_AI_CARD.radius, PLAYING_CARD.radius, size);
   // The face shrinks uniformly; it is edge-on before its shape matters.
   const fit = Math.min(width / TWO_AI_CARD.width, height / TWO_AI_CARD.height);
 
@@ -281,17 +296,19 @@
 /** A provider card lying flat in the stack or the fan. */
 const FanCard: FC<{ readonly frame: number; readonly id: ProviderId }> = ({ frame, id }) => {
   const state = cardAt(frame, id);
-  // The three that are not AI cards come up underneath the deck as it closes.
-  const opacity = id === "claude" || id === "local" ? 1 : ramp(frame, 2140, 2152);
   return (
     <Group x={960} y={state.y} rx={state.rx}>
       <Leaf
-        opacity={opacity}
         pose={{ x: state.x - 960, y: 0, z: state.z, rz: state.rz }}
         width={PLAYING_CARD.width + BLEED.x}
         height={PLAYING_CARD.height + BLEED.y}
       >
-        <CardFace id={id} {...PLAYING_CARD} />
+        {/* Hidden under Local, a card casts nothing: five stacked shadows would jump at f2140. */}
+        <CardFace
+          id={id}
+          {...PLAYING_CARD}
+          shadow={id === "claude" ? 1 : ramp(frame, TURNED, TURNED + 24)}
+        />
       </Leaf>
     </Group>
   );
@@ -367,7 +384,8 @@
   const originX = lerp(fromX, DARK_WINDOW_JOIN.centerX - DARK_WINDOW_JOIN.width / 2, along);
   const originY = lerp(fromY, DARK_WINDOW_JOIN.top, along);
 
-  const toDialog = ramp(frame, 2376, 2408, smootherstep);
+  // The sheet is whole before the window unfolds from behind it.
+  const toDialog = ramp(frame, 2376, 2404, smootherstep);
   const toWindow = ramp(frame, 2398, 2434, smootherstep);
   const clip = lerpBox(lerpBox(CARD, REGIONS.settingsDialog, toDialog), WINDOW, toWindow);
   const clipRadius = lerp(lerp(RADIUS.card, RADIUS.dialog, toDialog), RADIUS.window, toWindow);
@@ -422,50 +440,231 @@
   );
 };
 
-const ModelWindow: FC<{ readonly frame: number }> = ({ frame }) => {
-  const shape = modelShapeAt(frame);
-  const press =
-    settle(frame - 2234, VIDEO.fps, SPRING_SNAPPY, 6) - settle(frame - 2242, VIDEO.fps, SPRING_SNAPPY, 14);
-  const plates = ramp(frame, 2248, 2272);
-  const workspace = ramp(frame, 2424, 2448);
-  const { clip, scale, plateX, plateY } = shape;
+// Local's own mark becomes the monitor in the list header; the rows are wiped in under it.
 
-  return (
-    <Group x={shape.cx} y={shape.cy} rx={shape.rx}>
-      <Leaf
-        pose={{ x: 0, y: 0, z: shape.z, scale: 1 - 0.05 * press }}
-        width={shape.width + BLEED.x}
-        height={shape.height + BLEED.y}
-      >
-        <MorphRect width={shape.width} height={shape.height} radius={shape.radius} fill={CARD_FILL}>
-          {/* The visible plate region, rounded like the card, dialog or window it shows. */}
+/** The header's monitor glyph on P13: a 24-unit lucide icon at 32 plate px. */
+const HEADER_ICON = { cx: 1145, cy: 517, size: 32 } as const;
+/** Text bands of the model list on P13, uncovered top to bottom. */
+const LIST_BANDS = [
+  { y: 461, height: 109, start: 2266 },
+  { y: 602, height: 66, start: 2268 },
+  { y: 674, height: 66, start: 2270 },
+  { y: 746, height: 66, start: 2272 },
+  { y: 818, height: 66, start: 2274 },
+] as const;
+const BAND_FRAMES = 14;
+const LIST_READY = 2288;
+const ICON_LANDS = 2270;
+
+const LocalMark: FC<{ readonly frame: number; readonly shape: ModelShape }> = ({ frame, shape }) => {
+  if (frame >= LIST_READY) return null;
+  const u = ramp(frame, 2244, ICON_LANDS, glide);
+  const size = lerp(84, HEADER_ICON.size * shape.scale, u);
+  const x = lerp(0, shape.plateX + HEADER_ICON.cx * shape.scale, u);
+  const y = lerp(-24, shape.plateY + HEADER_ICON.cy * shape.scale, u);
+  // The word drops out through the card's bottom edge.
+  const drop = ramp(frame, 2244, 2258, (t) => t * t);
+  return (
+    <>
+      <svg
+        width={84}
+        height={84}
+        viewBox="0 0 24 24"
+        fill="none"
+        stroke={`color-mix(in srgb, ${COLORS.ink} ${(100 * u).toFixed(2)}%, ${COLORS.blue})`}
+        strokeWidth={2}
+        strokeLinecap="round"
+        strokeLinejoin="round"
+        style={{
+          position: "absolute",
+          left: -42,
+          top: -42,
+          transformOrigin: "50% 50%",
+          transform: poseTransform({ x, y, scale: size / 84 }),
+        }}
+      >
+        <rect width="20" height="14" x="2" y="3" rx="2" />
+        <path d="M8 21h8" />
+        <path d="M12 17v4" />
+      </svg>
+      {drop < 1 ? (
+        <div
+          style={{
+            position: "absolute",
+            left: -PLAYING_CARD.width / 2,
+            width: PLAYING_CARD.width,
+            top: PLAYING_CARD.height / 2 - 66,
+            textAlign: "center",
+            fontFamily: FONTS.ui,
+            fontSize: 28,
+            lineHeight: "34px",
+            fontWeight: 500,
+            color: COLORS.ink,
+            transform: poseTransform({ x: 0, y: (shape.height / 2 - PLAYING_CARD.height / 2 + 80) * drop }),
+          }}
+        >
+          {FAN_CARDS.local.label}
+        </div>
+      ) : null}
+    </>
+  );
+};
+
+/** Card-colored covers that slide off the list, left to right. The plate below never moves. */
+const ListCovers: FC<{ readonly frame: number }> = ({ frame }) => {
+  if (frame >= LIST_READY) return null;
+  return (
+    <>
+      {/* Header rule, row tops and gaps: hidden until the first bands are open. */}
+      {LIST_BANDS.map(({ y, height, start }) => {
+        const u = ramp(frame, start, start + BAND_FRAMES);
+        return (
           <div
+            key={y}
             style={{
               position: "absolute",
               left: 0,
               top: 0,
-              width: clip.width * scale,
-              height: clip.height * scale,
-              borderRadius: shape.clipRadius * scale,
-              overflow: "hidden",
-              transformOrigin: "0 0",
-              transform: poseTransform({ x: plateX + clip.x * scale, y: plateY + clip.y * scale }),
-              opacity: plates,
-            }}
-          >
-            {/* Covered by the light workspace once it is fully in. */}
-            {workspace < 1 ? (
-              <PlateImage src={PLATE_FILES.p13} x={-clip.x * scale} y={-clip.y * scale} scale={scale} />
-            ) : null}
-            <PlateImage
-              src={PLATE_FILES.p19Light}
-              x={-clip.x * scale}
-              y={-clip.y * scale}
-              scale={scale}
-              opacity={workspace}
-            />
-          </div>
+              width: CARD.width,
+              height: height + 6,
+              background: CARD_FILL,
+              clipPath: `inset(0 0 0 ${(100 * u).toFixed(3)}%)`,
+              transform: poseTransform({ x: CARD.x, y: y - 3 }),
+            }}
+          />
+        );
+      })}
+      {/* The plate's own glyph waits under a patch until the travelling one lands on it. */}
+      <div
+        style={{
+          position: "absolute",
+          left: 0,
+          top: 0,
+          width: 40,
+          height: 40,
+          background: CARD_FILL,
+          transform: poseTransform({ x: HEADER_ICON.cx - 20, y: HEADER_ICON.cy - 20 }),
+        }}
+      />
+    </>
+  );
+};
+
+// Settings is a real sheet over the real window.
+
+/** P13's dialog including its 1 px edge. */
+const DIALOG: Box = { x: 580, y: 300, width: 1720, height: 1200 };
+/** P13 behind the dialog is P19 under exactly this much black. */
+const SCRIM = 0.14;
+const DISMISS = { start: 2422, end: 2448 } as const;
+
+/** Drawn in plate pixels inside the window shape, which clips the sheet as it leaves. */
+const SettingsSheet: FC<{ readonly frame: number }> = ({ frame }) => {
+  // Eases off its rest, then falls away: under the window's bottom edge by f2448.
+  const u = ramp(frame, DISMISS.start, DISMISS.end, (t) => t * t * (2.2 - 1.2 * t));
+  if (u >= 1) return null;
+  const scale = 1 - 0.08 * ramp(frame, DISMISS.start, DISMISS.start + 14);
+  return (
+    <div
+      style={{
+        position: "absolute",
+        left: 0,
+        top: 0,
+        width: DIALOG.width,
+        height: DIALOG.height,
+        transformOrigin: "50% 50%",
+        transform: poseTransform({ x: DIALOG.x, y: DIALOG.y + 1580 * u, scale }),
+        borderRadius: RADIUS.dialog,
+        boxShadow: "0 4px 12px rgba(0, 0, 0, 0.10), 0 24px 80px rgba(0, 0, 0, 0.16)",
+      }}
+    >
+      <div style={{ position: "absolute", inset: 0, borderRadius: RADIUS.dialog, overflow: "hidden" }}>
+        <PlateImage src={PLATE_FILES.p13} x={-DIALOG.x} y={-DIALOG.y} scale={1} />
+      </div>
+    </div>
+  );
+};
+
+const ModelWindow: FC<{ readonly frame: number }> = ({ frame }) => {
+  const shape = modelShapeAt(frame);
+  const hover = hoverLocal(frame);
+  const press = pressAt(frame, LOCAL_CLICK, 5, 14);
+  const flash = frame < LOCAL_CLICK ? 0 : 1 - ramp(frame, LOCAL_CLICK, LOCAL_CLICK + 12);
+  const { clip, scale, plateX, plateY } = shape;
+  const lift = ramp(frame, DISMISS.start, DISMISS.end - 4);
+
+  return (
+    <Group x={shape.cx} y={shape.cy} rx={shape.rx}>
+      <Leaf
+        pose={{ x: 0, y: 0, z: shape.z + 30 * hover, scale: 1 + 0.045 * hover - 0.075 * press }}
+        width={shape.width + BLEED.x}
+        height={shape.height + BLEED.y}
+      >
+        <MorphRect
+          width={shape.width}
+          height={shape.height}
+          radius={shape.radius}
+          fill={CARD_FILL}
+          drop={16 + 12 * Math.max(0, hover - press)}
+        >
+          {/* The visible plate region, rounded like the card, dialog or window it shows. */}
+          {frame >= 2244 ? (
+            <div
+              style={{
+                position: "absolute",
+                left: 0,
+                top: 0,
+                width: clip.width * scale,
+                height: clip.height * scale,
+                borderRadius: shape.clipRadius * scale,
+                overflow: "hidden",
+                transformOrigin: "0 0",
+                transform: poseTransform({ x: plateX + clip.x * scale, y: plateY + clip.y * scale }),
+              }}
+            >
+              <div
+                style={{
+                  position: "absolute",
+                  left: 0,
+                  top: 0,
+                  width: PLATE_SIZE.width,
+                  height: PLATE_SIZE.height,
+                  transformOrigin: "0 0",
+                  transform: poseTransform({ x: -clip.x * scale, y: -clip.y * scale, scale }),
+                }}
+              >
+                {frame >= 2376 ? (
+                  <>
+                    <PlateImage src={PLATE_FILES.p19Light} x={0} y={0} scale={1} />
+                    {lift < 1 ? (
+                      <div style={{ position: "absolute", inset: 0, background: "#000", opacity: SCRIM * (1 - lift) }} />
+                    ) : null}
+                    <SettingsSheet frame={frame} />
+                  </>
+                ) : (
+                  <PlateImage src={PLATE_FILES.p13} x={0} y={0} scale={1} />
+                )}
+                <ListCovers frame={frame} />
+              </div>
+            </div>
+          ) : null}
+          <LocalMark frame={frame} shape={shape} />
           <ModelHighlight frame={frame} shape={shape} />
+          {hover > 0 || flash > 0 ? (
+            <div
+              style={{
+                position: "absolute",
+                left: -shape.width / 2,
+                top: -shape.height / 2,
+                width: shape.width,
+                height: shape.height,
+                borderRadius: shape.radius,
+                boxSizing: "border-box",
+                border: `${(3 * hover).toFixed(3)}px solid ${COLORS.blue}`,
+                background: `rgba(37, 99, 235, ${(0.04 * hover + 0.14 * flash * (frame >= LOCAL_CLICK ? 1 : 0)).toFixed(4)})`,
+              }}
+            />
+          ) : null}
           {frame < 2264 ? (
             <CardRim
               width={shape.width}
@@ -475,7 +674,6 @@
             />
           ) : null}
         </MorphRect>
-        <CardMark id="local" height={PLAYING_CARD.height} opacity={1 - ramp(frame, 2244, 2258)} />
       </Leaf>
     </Group>
   );
@@ -508,14 +706,27 @@
 // Beat
 // ---------------------------------------------------------------------------
 
+const LOCAL_TIP: Point = { x: 1008, y: 654 };
+
+/** One hand-like stroke with a slight sideways bow. */
+const stroke = (a: Point, b: Point, u: number): Point => {
+  const bow = Math.sin(Math.PI * u) * 0.06;
+  return {
+    x: a.x + (b.x - a.x) * u - (b.y - a.y) * bow,
+    y: a.y + (b.y - a.y) * u + (b.x - a.x) * bow,
+  };
+};
+
 /** Enters from below the frame, presses Local at f2240, then leaves downward. */
-const CURSOR: CursorScript = {
-  start: { x: 1500, y: 1180 },
-  actions: [
-    { kind: "move", startFrame: 2176, durationInFrames: 52, to: { x: 1008, y: 654 } },
-    { kind: "click", frame: 2240 },
-    { kind: "move", startFrame: 2252, durationInFrames: 40, to: { x: 1260, y: 1200 } },
-  ],
+const CURSOR: CursorFeelScript = {
+  at: (frame) =>
+    stroke(
+      stroke({ x: 1500, y: 1180 }, LOCAL_TIP, ramp(frame, 2176, 2230, EASE.cursor)),
+      { x: 1260, y: 1220 },
+      ramp(frame, 2252, 2292, smootherstep),
+    ),
+  hovers: [LOCAL_HOVER],
+  clicks: [{ frame: LOCAL_CLICK, at: () => LOCAL_TIP }],
 };
 
 export const B6YourAi: FC<{ readonly frame: number }> = ({ frame }) => {
@@ -548,9 +759,8 @@
       {/* The siblings are tucked below the frame by f2290. */}
       {frame < 2292 ? (
         <>
-          {STACKED.map((id) => (
-            <FanCard key={id} frame={frame} id={id} />
-          ))}
+          {/* Mounted once Local is flat and covers them completely. */}
+          {turning ? null : STACKED.map((id) => <FanCard key={id} frame={frame} id={id} />)}
           {/* f2140 swaps each turned card for a flat one on identical pixels. */}
           {turning ? <TurningCard frame={frame} id="claude" side={1} /> : <FanCard frame={frame} id="claude" />}
         </>
@@ -561,7 +771,7 @@
       {/* Off screen at both ends. */}
       {frame >= 2176 && frame < 2294 ? (
         <div style={{ ...FRAME_LAYER, transform: atDepth(60) }}>
-          <Cursor state={interpolateCursor(frame, VIDEO.fps, CURSOR)} size={46} />
+          <Cursor state={cursorFeel(frame, CURSOR)} size={58} />
         </div>
       ) : null}
 
diff --git a/video/src/beats/B7Export.tsx b/video/src/beats/B7Export.tsx
--- a/video/src/beats/B7Export.tsx
+++ b/video/src/beats/B7Export.tsx
@@ -20,6 +20,7 @@
   type PaperId,
 } from "../components/ExportCard";
 import { IconLSvg, IconPageSvg, IconTileSvg } from "../components/IconLayers";
+import { pressAt } from "../components/Cursor";
 import { DARK_WINDOW_JOIN } from "../lib/handoffs";
 import { glide, lerp, poseTransform, ramp, smootherstep, smoothstep, type Pose } from "../lib/motion";
 import { PLATE_FILES, PLATE_SIZE, REGIONS } from "../lib/plates";
@@ -85,34 +86,64 @@
 // The dark window: recedes for the export (f2520), then becomes the tile (f2640)
 // ---------------------------------------------------------------------------
 
+/** Odd length: edge-on falls between two frames, so the turning window never blinks out. */
+const TUMBLE = { start: 2645, end: 2686 } as const;
+
+/** The window's journey into the icon: it tumbles backward and lands as the squircle tile. */
 const Window: FC<{ readonly frame: number }> = ({ frame }) => {
-  const back = ramp(frame, 2520, 2572, glide) * (1 - ramp(frame, 2640, 2688, smootherstep));
   const shrink = ramp(frame, 2640, 2688, smootherstep);
+  const back = ramp(frame, 2520, 2572, glide) * (1 - shrink);
+  const flip = ramp(frame, TUMBLE.start, TUMBLE.end, smootherstep);
+  const front = flip < 0.5;
+  // Both faces share one width, so the edge that swaps them is continuous.
   const width = lerp(DARK_WINDOW_JOIN.width, WINDOW_END.size, shrink);
-  const height = lerp(DARK_WINDOW_JOIN.height, WINDOW_END.size, shrink);
-  const scale = Math.max(width / PLATE_SIZE.width, height / PLATE_SIZE.height);
+  const pose = {
+    x: ICON.x,
+    y: lerp(DARK_WINDOW_JOIN.centerY, ICON.y, shrink),
+    // Pushed back while it turns, so its swinging edge stays behind the fan of papers.
+    z: 0.02 - 700 * back - 260 * Math.sin(Math.PI * flip),
+    rx: front ? 180 * flip : 180 * (flip - 1),
+  };
 
+  if (!front) {
+    return (
+      <Leaf pose={{ ...pose, scale: width / WINDOW_END.size }} width={ICON_BOX} height={ICON_BOX}>
+        <IconLayer>
+          <IconTileSvg size={ICON.size} idPrefix="b7t" />
+        </IconLayer>
+      </Leaf>
+    );
+  }
+  const scale = width / PLATE_SIZE.width;
+  const height = PLATE_SIZE.height * scale;
   return (
-    <Leaf
-      pose={{ x: ICON.x, y: lerp(DARK_WINDOW_JOIN.centerY, ICON.y, shrink), z: -700 * back }}
-      width={width + BLEED}
-      height={height + BLEED}
-      opacity={1 - 0.65 * back}
-    >
-        <MorphRect
-          width={width}
-          height={height}
-          radius={lerp(18, WINDOW_END.radius, shrink)}
-          fill={APP_THEME.dark.window}
-          shadow={1 - ramp(frame, 2660, 2688)}
-        >
-          <PlateImage
-            src={PLATE_FILES.p19Dark}
-            x={(-PLATE_SIZE.width * scale) / 2}
-            y={(-PLATE_SIZE.height * scale) / 2}
-            scale={scale}
-          />
-        </MorphRect>
+    <Leaf pose={pose} width={width + BLEED} height={height + BLEED}>
+      <MorphRect
+        width={width}
+        height={height}
+        radius={lerp(18, 60, shrink)}
+        fill={APP_THEME.dark.window}
+        shadow={1 - ramp(frame, 2640, 2660)}
+      >
+        <PlateImage
+          src={PLATE_FILES.p19Dark}
+          x={(-PLATE_SIZE.width * scale) / 2}
+          y={(-PLATE_SIZE.height * scale) / 2}
+          scale={scale}
+        />
+        {/* Dimmed, not see-through: PRISMA has to be able to disappear behind it. */}
+        <div
+          style={{
+            position: "absolute",
+            left: -width / 2 - 1,
+            top: -height / 2 - 1,
+            width: width + 2,
+            height: height + 2,
+            background: COLORS.obsidian,
+            opacity: 0.65 * ramp(frame, 2520, 2572, glide),
+          }}
+        />
+      </MorphRect>
     </Leaf>
   );
 };
@@ -149,10 +180,23 @@
   { kind: "protocol", paper: "kowalski", deal: 2, slot: 3, x: 640, y: 40, rz: 9, z: 20, fanZ: 12 },
 ];
 
+const PRISMA_SCALE = 0.6;
+
 /** Cards leave the window from the center out, 5 frames apart, each on a long glide. */
-function dealt(frame: number, order: number): { readonly u: number; readonly opacity: number } {
-  const start = 2520 + order * 5;
-  return { u: ramp(frame, start, start + 68, glide), opacity: ramp(frame, start, start + 8) };
+const dealStart = (order: number): number => 2520 + order * 5;
+const dealt = (frame: number, order: number): number =>
+  ramp(frame, dealStart(order), dealStart(order) + 68, glide);
+
+/**
+ * The whole deck stands up out of the window as one, f2520..2554. At 88° (plus the group's 6°)
+ * it is edge-on to the camera, so it needs no fade to arrive. Every card shares this turn:
+ * the planes stay parallel, and the files stay hidden behind PRISMA until they slide out.
+ */
+function standAt(frame: number): { readonly rx: number; readonly z: number } {
+  const rx = 88 * (1 - ramp(frame, 2520, 2554, glide));
+  // Lifts the deck's low edge clear of the window.
+  const half = (REGIONS.prismaDialog.height * PRISMA_SCALE * lerp(0.3, 1, dealt(frame, 0))) / 2;
+  return { rx, z: half * Math.sin((rx * Math.PI) / 180) };
 }
 
 /**
@@ -171,9 +215,30 @@
   readonly radius: number;
 }
 
+/** File to paper. Odd length, like every flip here, so no frame is exactly edge-on. */
+const TURN = { start: 2640, end: 2667 } as const;
+const isPaper = (frame: number): boolean => ramp(frame, TURN.start, TURN.end, smootherstep) >= 0.5;
+
+/**
+ * The export card turning over to the paper on its back. Left cards turn one way, right cards
+ * the other, so each inner edge swings behind. The inner pair rises further: two parallel cards
+ * would otherwise trade places in depth while they still overlap.
+ */
+function turnAt(frame: number, card: FileCard): { readonly ry: number; readonly lift: number } {
+  const flip = ramp(frame, TURN.start, TURN.end, smootherstep);
+  const dir = card.slot < 1.5 ? 1 : -1;
+  const inner = card.slot === 1 || card.slot === 2;
+  return {
+    ry: dir * 180 * (flip < 0.5 ? flip : flip - 1),
+    lift: (inner ? 340 : 50) * Math.sin(Math.PI * flip),
+  };
+}
+
 /** One card's whole journey: dealt out, gathered into the fan, slid into the pocket. */
 function fileCardAt(frame: number, card: FileCard): PaperState {
-  const { u } = dealt(frame, card.deal);
+  const u = dealt(frame, card.deal);
+  const { rx, z } = standAt(frame);
+  const { ry, lift } = turnAt(frame, card);
   const hover = hoverAt(frame);
   const gather = ramp(frame, 2640, 2680, smootherstep);
   const slide = ramp(frame, 2676, 2712, smootherstep);
@@ -190,7 +255,12 @@
     pose: {
       x: lerp(lerp(card.x * u, fanX, gather), slotX, slide),
       y: lerp(lerp(lerp(90, card.y, u) - HOVER.rise * hover, FAN_Y, gather), slotY, slide),
-      z: lerp(lerp(lerp(1, card.z, u) + HOVER.forward * hover, card.fanZ, gather), 0.04 + card.slot * 0.001, converge),
+      z:
+        lerp(lerp(lerp(1, card.z, u) + HOVER.forward * hover, card.fanZ, gather), 0.04 + card.slot * 0.001, converge) +
+        z +
+        lift,
+      rx,
+      ry,
       rz: lerp(lerp(card.rz * (u + (HOVER.open / OUTER_RZ) * hover), (card.slot - 1.5) * 9, gather), 0, slide),
       scale: lerp(0.3, 1, u),
     },
@@ -200,26 +270,30 @@
   };
 }
 
-/** The face of a card: the export file, cross-fading into a real paper page. */
+/** The face of a card: the export file, then the paper printed on its back. */
 const CardFace: FC<{ readonly frame: number; readonly card: FileCard; readonly state: PaperState }> = ({
   frame,
   card,
   state,
 }) => {
-  const fileOpacity = 1 - ramp(frame, 2646, 2664);
-  const pageOpacity = ramp(frame, 2650, 2672);
   const { width, height, radius } = state;
+  const paper = isPaper(frame);
+  // The face loses the light as it turns away from it.
+  const dim = 0.22 * Math.sin(Math.PI * ramp(frame, TURN.start, TURN.end, smootherstep));
 
   return (
     <MorphRect
       width={width}
       height={height}
       radius={radius}
-      fill={pageOpacity < 1 ? EXPORT_CARD_FILL : COLORS.white}
-      shadow={1 - ramp(frame, 2708, 2720)}
+      fill={paper ? COLORS.white : EXPORT_CARD_FILL}
+      // Casts nothing while it is still stacked behind PRISMA.
+      shadow={ramp(frame, dealStart(card.deal), dealStart(card.deal) + 20) * (1 - ramp(frame, 2708, 2720))}
       drop={10}
     >
-      {fileOpacity > 0 ? (
+      {paper ? (
+        <PaperPage paper={card.paper} width={width} />
+      ) : (
         <div
           style={{
             position: "absolute",
@@ -231,20 +305,31 @@
               y: 0,
               scale: Math.min(width / EXPORT_CARD.width, height / EXPORT_CARD.height),
             }),
-            opacity: fileOpacity,
           }}
         >
           <ExportCardFace kind={card.kind} />
         </div>
+      )}
+      {dim > 0 ? (
+        <div
+          style={{
+            position: "absolute",
+            left: -width / 2 - 1,
+            top: -height / 2 - 1,
+            width: width + 2,
+            height: height + 2,
+            background: COLORS.obsidian,
+            opacity: dim,
+          }}
+        />
       ) : null}
-      {pageOpacity > 0 ? <PaperPage paper={card.paper} width={width} opacity={pageOpacity} /> : null}
     </MorphRect>
   );
 };
 
 const FileCardPlane: FC<{ readonly frame: number; readonly card: FileCard }> = ({ frame, card }) => {
+  if (frame <= dealStart(card.deal)) return null;
   const state = fileCardAt(frame, card);
-  const { opacity } = dealt(frame, card.deal);
   // Under the blue page from f2712, so they can leave before the icon swap.
   const covered = card.slot === FRONT_SLOT ? 1 : 1 - ramp(frame, 2712, 2720);
 
@@ -253,7 +338,7 @@
       pose={state.pose}
       width={state.width + BLEED}
       height={state.height + BLEED}
-      opacity={opacity * covered}
+      opacity={covered}
     >
       <CardFace frame={frame} card={card} state={state} />
     </Leaf>
@@ -303,22 +388,20 @@
 
 /** The Lindholm paper turns over (f2696..2720) and its back is the icon's blue page. */
 const FrontPaper: FC<{ readonly frame: number; readonly card: FileCard }> = ({ frame, card }) => {
+  if (frame <= dealStart(card.deal)) return null;
   const state = fileCardAt(frame, card);
-  const { opacity } = dealt(frame, card.deal);
-  const flip = ramp(frame, 2696, 2720, smootherstep);
+  const flip = ramp(frame, 2695, 2720, smootherstep);
   // Lift while turning so the swinging edge never cuts through the tile or the other papers.
   const lift = Math.sin(flip * Math.PI) * 90;
 
   return (
-    <Group pose={{ ...state.pose, z: (state.pose.z ?? 0) + lift, ry: 180 * flip }}>
+    <Group pose={{ ...state.pose, z: (state.pose.z ?? 0) + lift, ry: (state.pose.ry ?? 0) + 180 * flip }}>
       {/* Front white paper visible for ry in [0, 90°]; swaps at exact edge-on (zero width) so Chrome never Z-fights! */}
       {flip <= 0.5 ? (
         <Leaf
           pose={{ x: 0, y: 0, z: 1.0 }}
           width={state.width + BLEED}
           height={state.height + BLEED}
-          opacity={opacity}
-          hidden
         >
           <CardFace frame={frame} card={card} state={state} />
         </Leaf>
@@ -342,54 +425,149 @@
 // PRISMA dialog (the app's own counts)
 // ---------------------------------------------------------------------------
 
-const PRISMA_SCALE = 0.6;
-/** "Copy summary" in P18 plate pixels. */
-const COPY_BUTTON = { x: 1638, y: 1195, width: 220, height: 56 } as const;
+/** "Copy summary" in P18 plate pixels, measured. */
+const COPY_BUTTON = { x: 1639, y: 1195, width: 220, height: 56, radius: 18 } as const;
+const COPY_HIT = 2592;
+const LABEL_INSET = 18;
+
+/** The button is pressed on the beat, light crosses it, and it reads "Copied", as in the app. */
+const CopyButton: FC<{ readonly frame: number }> = ({ frame }) => {
+  if (frame < COPY_HIT - 5) return null; // the plate's own button
+  const press = pressAt(frame, COPY_HIT, 5, 14);
+  const turn = ramp(frame, COPY_HIT, COPY_HIT + 16, glide);
+  const sweep = ramp(frame, COPY_HIT + 2, COPY_HIT + 30);
+  const ring = ramp(frame, COPY_HIT, COPY_HIT + 24, (u) => 1 - (1 - u) ** 3);
+  const { width, height, radius } = COPY_BUTTON;
+  return (
+    <>
+      {/* The plate's own button, painted out: this one shrinks when pressed. */}
+      <div
+        style={{
+          position: "absolute",
+          left: COPY_BUTTON.x - 3,
+          top: COPY_BUTTON.y - 3,
+          width: width + 6,
+          height: height + 6,
+          background: APP_THEME.light.window,
+        }}
+      />
+      <div
+        style={{
+          position: "absolute",
+          left: 0,
+          top: 0,
+          width,
+          height,
+          transformOrigin: "50% 50%",
+          transform: poseTransform({ x: COPY_BUTTON.x, y: COPY_BUTTON.y, scale: 1 - 0.09 * press }),
+        }}
+      >
+        {ring > 0 && ring < 1 ? (
+          <div
+            style={{
+              position: "absolute",
+              inset: -4 - 22 * ring,
+              borderRadius: radius + 4 + 22 * ring,
+              border: `${(7 - 5 * ring).toFixed(3)}px solid ${COLORS.blueBright}`,
+              opacity: 1 - ring,
+            }}
+          />
+        ) : null}
+        <div style={{ position: "absolute", inset: 0, borderRadius: radius, overflow: "hidden", background: "#0A0A0B" }}>
+          <div style={{ transform: poseTransform({ x: 0, y: -height * turn }) }}>
+            {/* The plate's label only: its corners are not black. */}
+            <div
+              style={{
+                position: "relative",
+                left: LABEL_INSET,
+                width: width - 2 * LABEL_INSET,
+                height,
+                overflow: "hidden",
+              }}
+            >
+              <PlateImage src={PLATE_FILES.p18Clean} x={-COPY_BUTTON.x - LABEL_INSET} y={-COPY_BUTTON.y} scale={1} />
+            </div>
+            <div
+              style={{
+                width,
+                height,
+                lineHeight: `${height}px`,
+                textAlign: "center",
+                fontFamily: FONTS.ui,
+                fontSize: 26,
+                fontWeight: 500,
+                color: COLORS.white,
+              }}
+            >
+              Copied
+            </div>
+          </div>
+          {sweep > 0 && sweep < 1 ? (
+            <div
+              style={{
+                position: "absolute",
+                left: 0,
+                top: 0,
+                width: 90,
+                height,
+                background: "linear-gradient(90deg, rgba(255,255,255,0), rgba(255,255,255,0.34), rgba(255,255,255,0))",
+                transform: `translate3d(${(-120 + 360 * sweep).toFixed(3)}px, 0px, 0px) skewX(-20deg)`,
+              }}
+            />
+          ) : null}
+        </div>
+      </div>
+    </>
+  );
+};
 
+/** First frame PRISMA is wholly hidden by the closed fan of papers. */
+const TUCKED = 2680;
+/** Behind the four papers and narrower than their closed fan. */
+const TUCK = { scale: 0.3, z: -60 } as const;
+
 const PrismaCard: FC<{ readonly frame: number }> = ({ frame }) => {
-  const { u, opacity } = dealt(frame, 0);
-  const hover = hoverAt(frame);
-  const gather = ramp(frame, 2640, 2680, smootherstep);
   const box = REGIONS.prismaDialog;
   const width = box.width * PRISMA_SCALE;
   const height = box.height * PRISMA_SCALE;
   const radius = 32 * PRISMA_SCALE;
-  const highlight = ramp(frame, 2592, 2602);
+  if (frame <= dealStart(0)) return null;
+  const u = dealt(frame, 0);
+  const { rx, z } = standAt(frame);
+  const hover = hoverAt(frame);
+  // Shrinks and falls back first, so it is behind the papers before they close over it.
+  const tuck = ramp(frame, 2640, 2664, smootherstep);
 
   return (
-    // Fades as the four files turn into papers.
     <Leaf
       pose={{
         x: 0,
-        y: lerp(lerp(90, 0, u) - HOVER.rise * hover, FAN_Y, gather),
-        z: lerp(1, 160, u) + HOVER.forward * hover * (1 - gather),
-        scale: lerp(0.3, 1, u) * lerp(1, 0.3, gather),
+        y: lerp(lerp(90, 0, u) - HOVER.rise * hover, FAN_Y - 12, tuck),
+        z: lerp(lerp(1, 160, u) + HOVER.forward * hover, TUCK.z, tuck) + z,
+        rx,
+        scale: lerp(0.3, 1, u) * TUCK.scale ** tuck,
       }}
       width={width + BLEED}
       height={height + BLEED}
-      opacity={opacity * (1 - ramp(frame, 2648, 2670))}
     >
-        <MorphRect width={width} height={height} radius={radius} fill={APP_THEME.light.window} drop={10}>
-          <PlateImage
-            src={PLATE_FILES.p18Clean}
-            x={-width / 2 - box.x * PRISMA_SCALE}
-            y={-height / 2 - box.y * PRISMA_SCALE}
-            scale={PRISMA_SCALE}
-          />
-          <div
-            style={{
-              position: "absolute",
-              left: -width / 2 + (COPY_BUTTON.x - box.x) * PRISMA_SCALE - 6,
-              top: -height / 2 + (COPY_BUTTON.y - box.y) * PRISMA_SCALE - 6,
-              width: COPY_BUTTON.width * PRISMA_SCALE + 12,
-              height: COPY_BUTTON.height * PRISMA_SCALE + 12,
-              borderRadius: 14,
-              border: `3px solid ${COLORS.blue}`,
-              boxSizing: "border-box",
-              opacity: highlight,
-            }}
-          />
-        </MorphRect>
+      <MorphRect width={width} height={height} radius={radius} fill={APP_THEME.light.window} drop={10}>
+        <div
+          style={{
+            position: "absolute",
+            left: 0,
+            top: 0,
+            transformOrigin: "0 0",
+            transform: poseTransform({
+              x: -width / 2 - box.x * PRISMA_SCALE,
+              y: -height / 2 - box.y * PRISMA_SCALE,
+              scale: PRISMA_SCALE,
+            }),
+          }}
+        >
+          <PlateImage src={PLATE_FILES.p18Clean} x={0} y={0} scale={1} />
+          <CopyButton frame={frame} />
+        </div>
+      </MorphRect>
     </Leaf>
   );
 };
@@ -428,71 +606,90 @@
   );
 };
 
-const EndCopy: FC<{ readonly frame: number }> = ({ frame }) => (
-  <>
-    <Line frame={frame} order={0} centerY={470} height={176}>
-      <span
-        style={{
-          fontFamily: FONTS.display,
-          fontSize: 148,
-          fontWeight: 600,
-          letterSpacing: "-0.03em",
-          color: COLORS.bone,
-        }}
-      >
-        Locus
-      </span>
-    </Line>
-    <Line frame={frame} order={1} centerY={596} height={56}>
-      <span style={{ fontFamily: FONTS.ui, fontSize: 44, fontWeight: 500, letterSpacing: "-0.02em", color: COLORS.bone }}>
-        Full-text screening for systematic reviews
-      </span>
-    </Line>
-    <Line frame={frame} order={2} centerY={662} height={40}>
-      <span style={{ fontFamily: FONTS.ui, fontSize: 30, fontWeight: 500, color: COLORS.boneSoft }}>
-        Open source (MIT)
-      </span>
-    </Line>
-    <Line frame={frame} order={3} centerY={772} height={76}>
-      <span
-        style={{
-          display: "flex",
-          alignItems: "center",
-          gap: 16,
-          height: 76,
-          padding: "0 36px 0 40px",
-          borderRadius: 38,
-          background: COLORS.blue,
-          color: COLORS.white,
-          fontFamily: FONTS.ui,
-          fontSize: 34,
-          fontWeight: 600,
-          letterSpacing: "-0.01em",
-        }}
-      >
-        github.com/ifeakinloye/locus
-        <svg width={28} height={28} viewBox="0 0 24 24" fill="none" stroke={COLORS.white} strokeWidth={2.6}>
-          <path d="M6 18 18 6M8 6h10v10" strokeLinecap="round" strokeLinejoin="round" />
-        </svg>
-      </span>
-    </Line>
-    <Line frame={frame} order={4} centerY={884} height={38}>
-      <span
-        style={{
-          display: "flex",
-          gap: 48,
-          fontFamily: FONTS.ui,
-          fontSize: 28,
-          fontWeight: 500,
-          color: COLORS.boneSoft,
-        }}
-      >
-        <span>macOS Apple Silicon</span>
-        <span>Windows preview</span>
-      </span>
-    </Line>
-  </>
-);
+const EndCopy: FC<{ readonly frame: number }> = ({ frame }) => {
+  const sheen = ramp(frame, 2772, 2812);
+  return (
+    <>
+      <Line frame={frame} order={0} centerY={470} height={176}>
+        <span
+          style={{
+            fontFamily: FONTS.display,
+            fontSize: 148,
+            fontWeight: 600,
+            letterSpacing: "-0.03em",
+            color: COLORS.bone,
+          }}
+        >
+          Locus
+        </span>
+      </Line>
+      <Line frame={frame} order={1} centerY={596} height={56}>
+        <span style={{ fontFamily: FONTS.ui, fontSize: 44, fontWeight: 500, letterSpacing: "-0.02em", color: COLORS.bone }}>
+          Full-text screening for systematic reviews
+        </span>
+      </Line>
+      <Line frame={frame} order={2} centerY={662} height={40}>
+        <span style={{ fontFamily: FONTS.ui, fontSize: 30, fontWeight: 500, color: COLORS.boneSoft }}>
+          Open source (MIT)
+        </span>
+      </Line>
+      <Line frame={frame} order={3} centerY={772} height={76}>
+        <span
+          style={{
+            position: "relative",
+            overflow: "hidden",
+            display: "flex",
+            alignItems: "center",
+            gap: 16,
+            height: 76,
+            padding: "0 36px 0 40px",
+            borderRadius: 38,
+            background: COLORS.blue,
+            color: COLORS.white,
+            fontFamily: FONTS.ui,
+            fontSize: 34,
+            fontWeight: 600,
+            letterSpacing: "-0.01em",
+          }}
+        >
+          {/* One pass of light once the button has settled. */}
+          {sheen > 0 && sheen < 1 ? (
+            <span
+              style={{
+                position: "absolute",
+                left: 0,
+                top: 0,
+                width: 150,
+                height: 76,
+                background: "linear-gradient(90deg, rgba(255,255,255,0), rgba(255,255,255,0.30), rgba(255,255,255,0))",
+                transform: `translate3d(${(-200 + 940 * sheen).toFixed(3)}px, 0px, 0px) skewX(-20deg)`,
+              }}
+            />
+          ) : null}
+          github.com/ifeakinloye/locus
+          <svg width={28} height={28} viewBox="0 0 24 24" fill="none" stroke={COLORS.white} strokeWidth={2.6}>
+            <path d="M6 18 18 6M8 6h10v10" strokeLinecap="round" strokeLinejoin="round" />
+          </svg>
+        </span>
+      </Line>
+      <Line frame={frame} order={4} centerY={884} height={38}>
+        <span
+          style={{
+            display: "flex",
+            gap: 48,
+            fontFamily: FONTS.ui,
+            fontSize: 28,
+            fontWeight: 500,
+            color: COLORS.boneSoft,
+          }}
+        >
+          <span>macOS Apple Silicon</span>
+          <span>Windows preview</span>
+        </span>
+      </Line>
+    </>
+  );
+};
 
 // ---------------------------------------------------------------------------
 // Beat
@@ -503,28 +700,20 @@
 
 export const B7Export: FC<{ readonly frame: number }> = ({ frame }) => {
   const layered = frame < ICON_SWAP;
-  const tileIn = ramp(frame, 2668, 2688);
   const rise = ramp(frame, 2656, 2684, glide);
   const flatten = ramp(frame, 2708, 2720, smootherstep);
   const settleIn = ramp(frame, 2720, 2756, glide);
+  /** The blue page clicks home: the whole icon gives a little and springs back. */
+  const seat = 1 - 0.035 * Math.sin(Math.min(1, Math.max(0, (frame - 2720) / 9)) * Math.PI);
 
   return (
     <>
       <DarkCanvas />
 
-      {/* Fully covered by the tile from f2688. */}
-      {frame < 2692 ? <Window frame={frame} /> : null}
+      {layered ? <Window frame={frame} /> : null}
 
       {layered ? (
         <>
-          {tileIn > 0 ? (
-            <Leaf pose={{ x: ICON.x, y: ICON.y, z: 0.02 }} width={ICON_BOX} height={ICON_BOX} opacity={tileIn}>
-              <IconLayer>
-                <IconTileSvg size={ICON.size} idPrefix="b7t" />
-              </IconLayer>
-            </Leaf>
-          ) : null}
-
           <Group pose={{ x: GROUP.x, y: GROUP.y, rx: GROUP.rx * (1 - ramp(frame, 2640, 2680, smootherstep)) }}>
             {FILE_CARDS.map((card) =>
               card.slot === FRONT_SLOT ? (
@@ -533,7 +722,8 @@
                 <FileCardPlane key={card.kind} frame={frame} card={card} />
               ),
             )}
-            {frame < 2672 ? <PrismaCard frame={frame} /> : null}
+            {/* The closed fan covers it completely from f2676. */}
+            {frame < TUCKED ? <PrismaCard frame={frame} /> : null}
           </Group>
 
           {/* The L starts below the frame and settles in front of the papers. */}
@@ -558,7 +748,7 @@
           pose={{
             x: ICON.x,
             y: lerp(ICON.y, 286, settleIn),
-            scale: lerp(1, 176 / ICON.size, settleIn),
+            scale: lerp(1, 176 / ICON.size, settleIn) * seat,
           }}
           width={ICON_BOX}
           height={ICON_BOX}
```

## 8. Final QA

Run after all lanes land.

1. `cd video && npx tsc --noEmit` passes.
2. `grep -rnE "blur\(|perspective\(|will-change|<Sequence" src` shows only the matches allowed in section 2.
3. Each join frame matches the v9 render of the same frame.
4. A frame-to-frame scan of all 2880 frames shows no new single-frame spike.
5. Watch f1100–1400, f1950–2050 and f2400–2730 at full speed, then at quarter speed.

### What the prototype measured

| Check | Result |
|---|---|
| Join frames against v9, mean difference out of 255 | `0` at 300, 732, 1036, 1716 and 2112. `0.024` at 2520 (max 4). |
| Whole-frame spikes | None new. The f1872 spike is gone. |
| 32-px tile scan | New hits sit on moving edges in the flips (f1970–1977, f2652–2659), small ticks (f291, 519, 527, 2124, 2434, 2721) and the intended click flash at f2240. |
| `tsc --noEmit` | Passes |

The join numbers compare full-size stills. The scans used half-size JPEG frames of the full film. The finished MP4 with audio has not been rendered.

### Left alone

`Headline.tsx` draws outside the 3D stage, so outgoing headlines shift by a whole pixel for one frame (f421, 1355, 1701, 2099 and 2629). v9 does this too. It is hard to see at full speed, and it is the first thing to fix if a later pass opens that file.
