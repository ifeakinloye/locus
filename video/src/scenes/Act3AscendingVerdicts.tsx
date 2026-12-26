import type { FC } from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame, useVideoConfig } from "remotion";

import { Cursor } from "../components/Cursor";
import { WordReveal } from "../components/EditorialRail";
import {
  EASE,
  SPRING_CAMERA,
  SPRING_EXIT,
  SPRING_VERDICT,
  clamp,
  interpolateCursor,
  lerp,
  springAt,
  tween,
} from "../lib/motion";
import { APP_THEME, COLORS, FONTS, LAYOUT, SHADOWS } from "../lib/tokens";

/**
 * 4 real verdict rows landing on generous 39-frame (~0.65s) ascending musical beats!
 * Global frames: f990 (Not met), f1029 (Met A4), f1068 (Met B4), f1107 (Met D5), f1155 (Suggestion).
 */
const VERDICT_ROWS = [
  { start: 53, y: 260, h: 60 }, // lands f60 (global f990): Adolescent population -> Not met
  { start: 92, y: 320, h: 58 }, // lands f99 (global f1029): RCT -> Met
  { start: 131, y: 378, h: 58 }, // lands f138 (global f1068): Telehealth CBT -> Met
  { start: 170, y: 438, h: 64 }, // lands f177 (global f1107): Validated anxiety scale -> Met
] as const;

/**
 * Act 3 · Ascending AI Criteria Verdicts (local f0..510 = global f930..1440 / 15.5–24.0s).
 *
 * Full-stage studio composition showing TWO 100% UNCLIPPED native Locus surfaces side-by-side:
 *   - Left: Clean academic PDF page (`Lindholm et al., 2024`, exact white paper rect)
 *   - Right: Exact Right Screening Panel (`x=2138..2880` — ZERO `[↑]` sliver!)
 *
 * Dramatic 0.5s breath -> 4 real verdicts pop in rhythmically with our ascending musical pitch
 * motif -> Suggestion: Exclude + p. 1 / p. 2 chips -> generous 2.2s hold -> poised unhurried
 * human cursor glides to p. 1, pauses, clicks crisply, launching the Act 4 quote dive!
 */
export const Act3AscendingVerdicts: FC = () => {
  const f = useCurrentFrame(); // 0..510
  const { fps } = useVideoConfig();

  const enterP = springAt(f, fps, SPRING_CAMERA, { durationInFrames: 30 });
  // Causal zoom directly into Act 4 (starts right after the p. 1 click, overlapping Act 4 cleanly — zero empty cream gap!)
  const exitZoomP = f >= 488 ? springAt(f - 488, fps, SPRING_EXIT, { durationInFrames: 32 }) : 0;

  // Gentle cinematic camera breathing drift toward the right screening panel
  const stageScale = lerp(0.96, 1.0, enterP) * lerp(1.0, 1.03, tween(f, [40, 420], [0, 1], EASE.inOut));
  const panelFocusShift = lerp(0, -18, tween(f, [60, 260], [0, 1], EASE.inOut));

  // Unhurried, poised human cursor glides gently to "p. 1" (panel-local x=136, y=206 -> screen x, y)
  // Right panel card sits at left=986, top=164, width=780 (scale = 780 / 742 = 1.0512)
  const panelScale = 780 / 742;
  const panelLeft = 986;
  const panelTop = 148;
  // Exact center of "p. 1" chip inside right panel: plate x=2274, y=206 -> panel-local (136, 206)
  const p1ScreenX = panelLeft + (2274 - 2138) * panelScale;
  const p1ScreenY = panelTop + 206 * panelScale;

  const cursor = interpolateCursor(f, fps, {
    start: { x: 1520, y: 690 },
    actions: [
      { kind: "move", startFrame: 368, durationInFrames: 54, to: { x: p1ScreenX + 16, y: p1ScreenY + 10 }, arc: -0.1 },
      { kind: "click", frame: 446 },
    ],
  });
  const cursorOpacity = clamp(tween(f, [360, 376], [0, 1]), 0, 1);

  return (
    <AbsoluteFill>
      {/* Centered clean Geist headline */}
      <div
        style={{
          position: "absolute",
          left: 0,
          right: 0,
          top: 56,
          display: "flex",
          justifyContent: "center",
          opacity: clamp(1 - exitZoomP * 1.4, 0, 1),
        }}
      >
        <WordReveal
          text="AI checks every criterion."
          age={f}
          fps={fps}
          staggerFrames={3}
          justify="center"
          color={COLORS.ink}
          fontFamily={FONTS.display}
          fontSize={64}
          lineHeight={72}
          fontWeight={600}
          letterSpacing="-0.04em"
        />
      </div>

      {/* Main studio stage: Clean unclipped PDF sheet (left) + Exact unclipped Right Panel (right) */}
      <AbsoluteFill
        style={{
          transform: `translateX(${panelFocusShift.toFixed(2)}px) scale(${(stageScale * lerp(1, 1.12, exitZoomP)).toFixed(4)})`,
          transformOrigin: `${p1ScreenX.toFixed(0)}px ${p1ScreenY.toFixed(0)}px`,
          opacity: clamp(enterP * 1.4, 0, 1) * clamp(1 - exitZoomP * 0.9, 0, 1),
        }}
      >
        {/* Left: Clean Unclipped Academic PDF Sheet (`P08`, white paper x=692..1971, y=152..1560) */}
        <div
          style={{
            position: "absolute",
            left: 162,
            top: 148,
            width: 780,
            height: 878,
            borderRadius: 20,
            overflow: "hidden",
            background: COLORS.white,
            border: "1px solid rgba(10,10,11,0.08)",
            boxShadow: SHADOWS.windowResting,
          }}
        >
          <Img
            src={staticFile("plates/P01-lindholm-before.png")}
            style={{
              position: "absolute",
              left: -692 * (780 / 1279),
              top: -152 * (780 / 1279),
              width: LAYOUT.plateWidth * (780 / 1279),
              height: LAYOUT.plateHeight * (780 / 1279),
              maxWidth: "none",
            }}
          />
        </div>

        {/* Right: Exact Unclipped Right Screening Panel (`x=2138..2880` = 742px, ZERO `[↑]` sliver!) */}
        <div
          style={{
            position: "absolute",
            left: panelLeft,
            top: panelTop,
            width: 780,
            height: 878,
            borderRadius: 20,
            overflow: "hidden",
            background: APP_THEME.light.tray,
            border: "1px solid rgba(10,10,11,0.09)",
            boxShadow: SHADOWS.windowFloating,
          }}
        >
          {/* Scaled panel coordinate system (742px native -> 780px display) */}
          <div
            style={{
              position: "absolute",
              left: 0,
              top: 0,
              width: 742,
              height: 800,
              transform: `scale(${panelScale.toFixed(5)})`,
              transformOrigin: "0 0",
            }}
          >
            {/* Top Chat | Criteria | Flags native bar (y=0..92) */}
            <div style={{ position: "absolute", left: 0, top: 0, width: 742, height: 92, overflow: "hidden" }}>
              <Img
                src={staticFile("plates/P08-lindholm-after.png")}
                style={{
                  position: "absolute",
                  left: -2138,
                  top: 0,
                  width: LAYOUT.plateWidth,
                  height: LAYOUT.plateHeight,
                  maxWidth: "none",
                }}
              />
            </div>

            {/* Suggestion: Exclude + p. 1 / p. 2 chips (lands at f225 = global f1155) */}
            {(() => {
              const p = springAt(f - 218, fps, SPRING_VERDICT);
              if (p <= 0.01) return null;
              return (
                <div
                  style={{
                    position: "absolute",
                    left: 0,
                    top: 96,
                    width: 742,
                    height: 156,
                    overflow: "hidden",
                    opacity: clamp(p * 1.4, 0, 1),
                    transform: `translateY(${((1 - p) * 16).toFixed(2)}px)`,
                  }}
                >
                  <Img
                    src={staticFile("plates/P08-lindholm-after.png")}
                    style={{
                      position: "absolute",
                      left: -2138,
                      top: -96,
                      width: LAYOUT.plateWidth,
                      height: LAYOUT.plateHeight,
                      maxWidth: "none",
                    }}
                  />
                </div>
              );
            })()}

            {/* Four real criterion verdict rows landing on generous ascending beats */}
            {VERDICT_ROWS.map((row) => {
              const p = springAt(f - row.start, fps, SPRING_VERDICT);
              if (p <= 0.01) return null;
              return (
                <div
                  key={row.y}
                  style={{
                    position: "absolute",
                    left: 0,
                    top: row.y,
                    width: 742,
                    height: row.h,
                    overflow: "hidden",
                    opacity: clamp(p * 1.4, 0, 1),
                    transform: `translateY(${((1 - p) * 18).toFixed(2)}px)`,
                  }}
                >
                  <Img
                    src={staticFile("plates/P08-lindholm-after.png")}
                    style={{
                      position: "absolute",
                      left: -2138,
                      top: -row.y,
                      width: LAYOUT.plateWidth,
                      height: LAYOUT.plateHeight,
                      maxWidth: "none",
                    }}
                  />
                </div>
              );
            })}

            {/* Grounded Q&A preview gently entering once verdicts settle (f268+) */}
            {(() => {
              const chatP = springAt(f - 268, fps, SPRING_CAMERA, { durationInFrames: 34 });
              if (chatP <= 0.01) return null;
              return (
                <div
                  style={{
                    position: "absolute",
                    left: 0,
                    top: 536,
                    width: 742,
                    height: 310,
                    overflow: "hidden",
                    opacity: clamp(chatP * 1.3, 0, 1),
                    transform: `translateY(${((1 - chatP) * 18).toFixed(2)}px)`,
                  }}
                >
                  <Img
                    src={staticFile("plates/P08-lindholm-after.png")}
                    style={{
                      position: "absolute",
                      left: -2138,
                      top: -536,
                      width: LAYOUT.plateWidth,
                      height: LAYOUT.plateHeight,
                      maxWidth: "none",
                    }}
                  />
                </div>
              );
            })()}
          </div>
        </div>
      </AbsoluteFill>

      {/* Poised single human cursor gliding smoothly to p. 1 */}
      {cursorOpacity > 0.01 ? (
        <Cursor state={cursor} size={36} opacity={cursorOpacity * (1 - exitZoomP)} />
      ) : null}
    </AbsoluteFill>
  );
};
