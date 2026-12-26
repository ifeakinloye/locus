import type { FC } from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame, useVideoConfig } from "remotion";

import { WordReveal } from "../components/EditorialRail";
import {
  SPRING_CAMERA,
  SPRING_EDITORIAL,
  SPRING_EXIT,
  SPRING_FAN,
  SPRING_VERDICT,
  clamp,
  lerp,
  springAt,
} from "../lib/motion";
import { APP_THEME, COLORS, FONTS, LAYOUT, SHADOWS } from "../lib/tokens";

const EXPORT_FILES = [
  { name: "decisions.csv", note: "Human decisions & verdicts" },
  { name: "evidence.csv", note: "Verified PDF quotes" },
  { name: "protocol.md", note: "Review protocol" },
  { name: "criteria.json", note: "Structured criteria" },
  { name: "Covidence note", note: "One-click clipboard copy" },
] as const;

/**
 * Act 7 · Scientific Rigor & Clean PRISMA Export (local f0..330 = global f2670..3000 / 44.5–50.0s).
 *
 * ZERO clipped toolbars, ZERO `[↑]` slivers, ZERO Figma boxes, ZERO background paper bleed!
 * - Part A (0..165 / 2.75s): Exact unclipped Right Panel (`P14-two-ai.png`, x=2138..2880)
 *   showing "The AI models disagree" (Screener 1 Exclude vs Screener 2 Include) floating
 *   cleanly beside crisp typography "Two AIs disagree. You decide."
 * - Part B (165..330 / 2.75s): Exact unclipped complete PRISMA 2020 Export Modal
 *   (`P18-prisma-clean.png`, exact 917x781 modal sheet — ZERO background text bleeding behind!)
 *   paired beside our single `$good-ui` soft export tray under "PRISMA 2020 & Covidence ready."
 */
export const Act7RigorAndExport: FC = () => {
  const f = useCurrentFrame(); // 0..330
  const { fps } = useVideoConfig();

  // Give Part B (PRISMA + Export Bundle) +0.4s extra breathing room (local f0..352)
  const inPartA = f < 164;
  const inPartB = f >= 154;

  // ---- Part A: Unclipped Two-AI Disagreement Panel (0..160) ----
  const partAIn = springAt(f, fps, SPRING_CAMERA, { durationInFrames: 24 });
  const partAOut = f >= 142 ? springAt(f - 142, fps, SPRING_EXIT, { durationInFrames: 20 }) : 0;
  const ai1P = springAt(f - 16, fps, SPRING_VERDICT);
  const ai2P = springAt(f - 36, fps, SPRING_VERDICT);
  const diffP = springAt(f - 56, fps, SPRING_VERDICT);

  // Right panel exact native width 742px -> display 820px (scale 1.105)
  const pScale = 820 / 742;

  // ---- Part B: Complete Unclipped PRISMA Modal + Single Soft Export Tray (154..352 = 3.3s!) ----
  const bf = Math.max(0, f - 156); // 0..196
  const partBIn = springAt(bf, fps, SPRING_CAMERA, { durationInFrames: 24 });
  const partBOut = bf >= 174 ? springAt(bf - 174, fps, SPRING_EXIT, { durationInFrames: 20 }) : 0;

  // Exact settled PRISMA modal sheet in P18-prisma-clean.png inset 4px cleanly for spotless corners
  const modalW = 860;
  const modalScale = modalW / 909;
  const modalH = Math.round(773 * modalScale);

  return (
    <AbsoluteFill>
      {/* ---------------- Part A: Two-AI Disagreement (Exact Unclipped Panel) ---------------- */}
      {inPartA ? (
        <AbsoluteFill
          style={{
            opacity: clamp(partAIn * 1.4, 0, 1) * (1 - partAOut),
          }}
        >
          {/* Left clean editorial statement */}
          <div
            style={{
              position: "absolute",
              left: 144,
              top: 540,
              width: 680,
              transform: "translateY(-52%)",
              display: "flex",
              flexDirection: "column",
              gap: 22,
            }}
          >
            <WordReveal
              text="Two AIs disagree. You decide."
              age={f}
              fps={fps}
              staggerFrames={3}
              color={COLORS.ink}
              fontFamily={FONTS.display}
              fontSize={76}
              lineHeight={86}
              fontWeight={600}
              letterSpacing="-0.04em"
            />
            <div
              style={{
                fontFamily: FONTS.ui,
                fontSize: 30,
                lineHeight: "42px",
                fontWeight: 500,
                color: COLORS.inkSoft,
                opacity: clamp(springAt(f - 22, fps, SPRING_EDITORIAL), 0, 1),
              }}
            >
              Compare verdicts side by side, or hide AI until you record your own decision.
            </div>
            <div
              style={{
                marginTop: 8,
                fontFamily: FONTS.ui,
                fontSize: 24,
                lineHeight: "32px",
                fontWeight: 500,
                color: COLORS.inkFaint,
                opacity: clamp(springAt(f - 36, fps, SPRING_EDITORIAL), 0, 1),
              }}
            >
              AI comparison assists a single reviewer — never a second human screener.
            </div>
          </div>

          {/* Right: Exact unclipped Right Screening Panel (`x=2138..2880` — ZERO `[↑]` sliver!) */}
          <div
            style={{
              position: "absolute",
              left: 936,
              top: 156,
              width: 820,
              height: 768,
              borderRadius: 22,
              overflow: "hidden",
              background: APP_THEME.light.tray,
              border: "1px solid rgba(10,10,11,0.09)",
              boxShadow: SHADOWS.windowFloating,
              transform: `scale(${lerp(0.95, 1.0, partAIn).toFixed(4)})`,
            }}
          >
            <div
              style={{
                position: "absolute",
                left: 0,
                top: 0,
                width: 742,
                height: 700,
                transform: `scale(${pScale.toFixed(5)})`,
                transformOrigin: "0 0",
              }}
            >
              {/* Header + "The AI models disagree" (y=0..238) */}
              <div style={{ position: "absolute", left: 0, top: 0, width: 742, height: 238, overflow: "hidden" }}>
                <Img
                  src={staticFile("plates/P14-two-ai.png")}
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

              {/* Screener 1 Exclude */}
              {ai1P > 0.01 ? (
                <div
                  style={{
                    position: "absolute",
                    left: 0,
                    top: 240,
                    width: 742,
                    height: 102,
                    overflow: "hidden",
                    opacity: clamp(ai1P * 1.4, 0, 1),
                    transform: `translateY(${((1 - ai1P) * 14).toFixed(2)}px)`,
                  }}
                >
                  <Img
                    src={staticFile("plates/P14-two-ai.png")}
                    style={{
                      position: "absolute",
                      left: -2138,
                      top: -240,
                      width: LAYOUT.plateWidth,
                      height: LAYOUT.plateHeight,
                      maxWidth: "none",
                    }}
                  />
                </div>
              ) : null}

              {/* Screener 2 Include */}
              {ai2P > 0.01 ? (
                <div
                  style={{
                    position: "absolute",
                    left: 0,
                    top: 344,
                    width: 742,
                    height: 108,
                    overflow: "hidden",
                    opacity: clamp(ai2P * 1.4, 0, 1),
                    transform: `translateY(${((1 - ai2P) * 14).toFixed(2)}px)`,
                  }}
                >
                  <Img
                    src={staticFile("plates/P14-two-ai.png")}
                    style={{
                      position: "absolute",
                      left: -2138,
                      top: -344,
                      width: LAYOUT.plateWidth,
                      height: LAYOUT.plateHeight,
                      maxWidth: "none",
                    }}
                  />
                </div>
              ) : null}

              {/* Ages 12 to 17 · Differs (clean subtle amber wash, NO Figma box!) */}
              {diffP > 0.01 ? (
                <div
                  style={{
                    position: "absolute",
                    left: 0,
                    top: 458,
                    width: 742,
                    height: 82,
                    overflow: "hidden",
                    opacity: clamp(diffP * 1.4, 0, 1),
                    transform: `translateY(${((1 - diffP) * 14).toFixed(2)}px)`,
                  }}
                >
                  <Img
                    src={staticFile("plates/P14-two-ai.png")}
                    style={{
                      position: "absolute",
                      left: -2138,
                      top: -458,
                      width: LAYOUT.plateWidth,
                      height: LAYOUT.plateHeight,
                      maxWidth: "none",
                    }}
                  />
                </div>
              ) : null}
            </div>
          </div>
        </AbsoluteFill>
      ) : null}

      {/* ---------------- Part B: Complete Unclipped PRISMA Modal + Soft Export Tray ---------------- */}
      {inPartB ? (
        <AbsoluteFill
          style={{
            opacity: clamp(partBIn * 1.4, 0, 1) * (1 - partBOut),
          }}
        >
          {/* Centered crisp headline */}
          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              top: 66,
              display: "flex",
              justifyContent: "center",
            }}
          >
            <WordReveal
              text="PRISMA 2020 & Covidence ready."
              age={bf}
              fps={fps}
              staggerFrames={3}
              justify="center"
              color={COLORS.ink}
              fontFamily={FONTS.display}
              fontSize={68}
              lineHeight={78}
              fontWeight={600}
              letterSpacing="-0.04em"
            />
          </div>

          {/* Left: Exact Complete Unclipped PRISMA Export Sheet (`981..1898 x 509..1290`, ZERO background bleed!) */}
          <div
            style={{
              position: "absolute",
              left: 256,
              top: 214,
              width: modalW,
              height: modalH,
              borderRadius: 24,
              overflow: "hidden",
              background: COLORS.white,
              border: "1px solid rgba(10,10,11,0.09)",
              boxShadow: SHADOWS.windowFloating,
              transform: `scale(${lerp(0.95, 1.0, partBIn).toFixed(4)})`,
            }}
          >
            <Img
              src={staticFile("plates/P18-prisma-clean.png")}
              style={{
                position: "absolute",
                left: -985 * modalScale,
                top: -513 * modalScale,
                width: LAYOUT.plateWidth * modalScale,
                height: LAYOUT.plateHeight * modalScale,
                maxWidth: "none",
              }}
            />
          </div>

          {/* Right: Single Clean `$good-ui` Soft Export Tray */}
          <div
            style={{
              position: "absolute",
              left: 1184,
              top: 214,
              width: 480,
              height: modalH,
              padding: 24,
              borderRadius: 24,
              background: "rgba(255, 255, 255, 0.94)",
              border: "1px solid rgba(10, 10, 11, 0.08)",
              boxShadow: SHADOWS.windowFloating,
              display: "flex",
              flexDirection: "column",
              justifyContent: "space-between",
              boxSizing: "border-box",
              opacity: clamp(springAt(bf - 14, fps, SPRING_FAN) * 1.4, 0, 1),
              transform: `translateX(${((1 - springAt(bf - 14, fps, SPRING_FAN)) * 48).toFixed(2)}px)`,
            }}
          >
            <div
              style={{
                fontFamily: FONTS.ui,
                fontSize: 24,
                fontWeight: 600,
                color: COLORS.inkSoft,
                padding: "4px 10px 8px",
              }}
            >
              Project export bundle
            </div>

            <div style={{ display: "flex", flexDirection: "column", gap: 10, flex: 1, justifyContent: "center" }}>
              {EXPORT_FILES.map((file, idx) => {
                const rowP = springAt(bf - (20 + idx * 6), fps, SPRING_EDITORIAL);
                return (
                  <div
                    key={file.name}
                    style={{
                      padding: "18px 20px",
                      borderRadius: 14,
                      background: idx === 4 ? "rgba(37, 99, 235, 0.08)" : "rgba(10, 10, 11, 0.03)",
                      display: "flex",
                      flexDirection: "column",
                      gap: 4,
                      opacity: clamp(rowP * 1.4, 0, 1),
                      transform: `translateY(${((1 - rowP) * 10).toFixed(2)}px)`,
                    }}
                  >
                    <div
                      style={{
                        fontFamily: idx === 4 ? FONTS.ui : FONTS.mono,
                        fontSize: 28,
                        fontWeight: 600,
                        color: idx === 4 ? COLORS.blue : COLORS.ink,
                        letterSpacing: "-0.015em",
                      }}
                    >
                      {file.name}
                    </div>
                    <div
                      style={{
                        fontFamily: FONTS.ui,
                        fontSize: 21,
                        fontWeight: 500,
                        color: COLORS.inkFaint,
                      }}
                    >
                      {file.note}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </AbsoluteFill>
      ) : null}
    </AbsoluteFill>
  );
};
