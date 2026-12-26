import type { FC } from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame, useVideoConfig } from "remotion";

import { DeviceFrame } from "../components/DeviceFrame";
import { WordReveal } from "../components/EditorialRail";
import { Keycap } from "../components/Keycap";
import {
  EASE,
  SPRING_CAMERA,
  SPRING_CARD,
  SPRING_COLLAPSE,
  SPRING_EDITORIAL,
  SPRING_EXIT,
  SPRING_FAN,
  clamp,
  lerp,
  springAt,
  tween,
} from "../lib/motion";
import { COLORS, FONTS, SHADOWS } from "../lib/tokens";

const PROTOCOL_CRITERIA = [
  "Adolescent population (12–17)",
  "Randomized controlled trial",
  "Synchronous telehealth CBT",
  "Validated anxiety scale",
] as const;

const PAPER_CARDS = [
  {
    plate: "plates/P01-lindholm-before.png",
    label: "Lindholm et al., 2024",
    journal: "J. Digital Psychiatry",
    x: 920,
    y: 590,
    angle: -6.5,
    delay: 10,
  },
  {
    plate: "plates/P03-mendez-before.png",
    label: "Mendez et al., 2025",
    journal: "Eur. Child & Adol. Psych.",
    x: 1245,
    y: 562,
    angle: 0.5,
    delay: 18,
  },
  {
    plate: "plates/P04-bauer-before.png",
    label: "Bauer et al., 2023",
    journal: "Rural Telehealth Review",
    x: 1570,
    y: 594,
    angle: 7.5,
    delay: 26,
  },
] as const;

/**
 * Act 2 · Protocol + Real Paper Deck & Unhurried Native Speed (local f0..510 = global f420..930 / 7.0–15.5s).
 *
 * - Part A (0..240 / 4.0s): Pays off "Every PDF beside your protocol." visually — a crisp
 *   contrasting dark charcoal Protocol card listing the 4 real criteria sits cleanly on the
 *   left beside a tactile 3-PDF fan on the right, holding generously so it reads effortlessly.
 * - Part B (240..510 / 4.5s): Complete unclipped Locus window (1460x912) flipping cleanly
 *   between papers on unhurried 1.0s beats (Lindholm -> Mendez -> Bauer -> Lindholm) with
 *   J/K keycaps docked cleanly OUTSIDE the window below (zero UI collision!), followed by
 *   a gentle camera glide emphasizing native speed.
 */
export const Act2ProtocolAndSpeed: FC = () => {
  const f = useCurrentFrame(); // 0..510
  const { fps } = useVideoConfig();

  const inPartA = f < 246;
  const inPartB = f >= 232;

  // ---- Part A: Protocol Card + 3-PDF Fan (0..240) ----
  const protoP = springAt(f - 4, fps, SPRING_CARD);
  const partAExit = f >= 216 ? springAt(f - 216, fps, SPRING_COLLAPSE, { durationInFrames: 26 }) : 0;

  // ---- Part B: Complete Unclipped Window + Unhurried J/K Flips (240..510) ----
  const bf = Math.max(0, f - 236); // 0..274
  const winInP = springAt(bf, fps, SPRING_CAMERA, { durationInFrames: 30 });
  const winExitP = bf >= 274 ? springAt(bf - 274, fps, SPRING_EXIT, { durationInFrames: 24 }) : 0;

  // Unhurried 58-frame (~1.0s) beats per paper so the viewer clearly sees each instant native swap
  let activePlate = "plates/P01-lindholm-before.png";
  let paperName = "Lindholm et al., 2024";
  let jPressAge: number | null = null;
  let kPressAge: number | null = null;
  let flipAge = 999;

  if (bf >= 198) {
    activePlate = "plates/P01-lindholm-before.png";
    paperName = "Lindholm et al., 2024";
    kPressAge = bf - 198;
    flipAge = bf - 198;
  } else if (bf >= 142) {
    activePlate = "plates/P04-bauer-before.png";
    paperName = "Bauer et al., 2023";
    jPressAge = bf - 142;
    flipAge = bf - 142;
  } else if (bf >= 84) {
    activePlate = "plates/P03-mendez-before.png";
    paperName = "Mendez et al., 2025";
    jPressAge = bf - 84;
    flipAge = bf - 84;
  }

  const flipKick = flipAge < 12 ? 1 + 0.007 * Math.sin((flipAge / 12) * Math.PI) : 1;
  // Subtle continuous camera breathing motion (gentle 3D tilt-to-level + slow push)
  const driftScale = lerp(0.985, 1.015, tween(bf, [0, 240], [0, 1], EASE.inOut));
  const rotY = lerp(3.5, 0, clamp(bf / 70, 0, 1));

  return (
    <AbsoluteFill>
      {/* ---------------- Part A: Real Protocol Card Beside Tactile 3-PDF Fan ---------------- */}
      {inPartA ? (
        <AbsoluteFill
          style={{
            opacity: clamp(1 - partAExit * 1.15, 0, 1),
            transform: `scale(${lerp(1, 0.96, partAExit).toFixed(4)})`,
          }}
        >
          {/* Centered crisp Geist headline */}
          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              top: 96,
              display: "flex",
              justifyContent: "center",
            }}
          >
            <WordReveal
              text="Every PDF beside your protocol."
              age={f}
              fps={fps}
              staggerFrames={3}
              justify="center"
              color={COLORS.ink}
              fontFamily={FONTS.display}
              fontSize={76}
              lineHeight={86}
              fontWeight={600}
              letterSpacing="-0.04em"
            />
          </div>

          {/* Contrasting Dark Charcoal Protocol Card on the left (x=140, w=540) */}
          <div
            style={{
              position: "absolute",
              left: 148,
              top: 318,
              width: 536,
              padding: "36px 38px",
              borderRadius: 24,
              background: "#141416",
              color: COLORS.bone,
              boxShadow: SHADOWS.windowFloating,
              border: "1px solid rgba(255,255,255,0.08)",
              boxSizing: "border-box",
              opacity: clamp(protoP * 1.5, 0, 1),
              transform: `translateY(${((1 - protoP) * 40).toFixed(2)}px) rotate(${lerp(-2, -1, protoP).toFixed(2)}deg)`,
            }}
          >
            <div
              style={{
                fontFamily: FONTS.ui,
                fontSize: 24,
                fontWeight: 500,
                color: COLORS.boneSoft,
                marginBottom: 8,
              }}
            >
              Review protocol
            </div>
            <div
              style={{
                fontFamily: FONTS.display,
                fontSize: 38,
                lineHeight: "44px",
                fontWeight: 600,
                letterSpacing: "-0.03em",
                color: COLORS.bone,
                marginBottom: 28,
              }}
            >
              Adolescent Anxiety CBT
            </div>

            <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
              {PROTOCOL_CRITERIA.map((crit, idx) => {
                const rowP = springAt(f - (18 + idx * 7), fps, SPRING_EDITORIAL);
                return (
                  <div
                    key={crit}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 14,
                      padding: "13px 16px",
                      borderRadius: 12,
                      background: "rgba(255,255,255,0.05)",
                      fontFamily: FONTS.ui,
                      fontSize: 25,
                      fontWeight: 500,
                      color: COLORS.bone,
                      opacity: clamp(rowP * 1.4, 0, 1),
                      transform: `translateX(${((1 - rowP) * 14).toFixed(2)}px)`,
                    }}
                  >
                    <span
                      style={{
                        width: 10,
                        height: 10,
                        borderRadius: "50%",
                        background: COLORS.greenDark,
                        flexShrink: 0,
                      }}
                    />
                    <span>{crit}</span>
                  </div>
                );
              })}
            </div>
          </div>

          {/* 3 Tactile Real PDF Cards fanning cleanly on the right */}
          {PAPER_CARDS.map((card, idx) => {
            const p = springAt(f - card.delay, fps, SPRING_FAN);
            const sway = Math.sin((f - card.delay) / 28 + idx * 1.7) * 0.9;
            const curX = lerp(960, card.x, p);
            const curY = lerp(820, card.y, p);
            const curAngle = lerp(0, card.angle, p) + sway;

            return (
              <div
                key={card.label}
                style={{
                  position: "absolute",
                  left: curX - 184,
                  top: curY - 246,
                  width: 368,
                  height: 492,
                  borderRadius: 18,
                  background: COLORS.white,
                  boxShadow: SHADOWS.windowFloating,
                  border: "1px solid rgba(10,10,11,0.08)",
                  overflow: "hidden",
                  opacity: clamp(p * 2.0, 0, 1),
                  transform: `rotate(${curAngle.toFixed(2)}deg) scale(${lerp(0.55, 1, p).toFixed(4)})`,
                  transformOrigin: "center center",
                }}
              >
                <div style={{ position: "relative", width: 368, height: 396, overflow: "hidden" }}>
                  <Img
                    src={staticFile(card.plate)}
                    style={{
                      position: "absolute",
                      left: -230,
                      top: -58,
                      width: 930,
                      height: 581,
                      maxWidth: "none",
                    }}
                  />
                </div>
                <div
                  style={{
                    height: 96,
                    padding: "14px 20px",
                    background: COLORS.white,
                    borderTop: "1px solid rgba(10,10,11,0.06)",
                    display: "flex",
                    flexDirection: "column",
                    justifyContent: "center",
                    gap: 3,
                    boxSizing: "border-box",
                  }}
                >
                  <div
                    style={{
                      fontFamily: FONTS.ui,
                      fontSize: 25,
                      fontWeight: 600,
                      color: COLORS.ink,
                      letterSpacing: "-0.015em",
                      whiteSpace: "nowrap",
                    }}
                  >
                    {card.label}
                  </div>
                  <div
                    style={{
                      fontFamily: FONTS.ui,
                      fontSize: 20,
                      fontWeight: 500,
                      color: COLORS.inkFaint,
                    }}
                  >
                    {card.journal}
                  </div>
                </div>
              </div>
            );
          })}
        </AbsoluteFill>
      ) : null}

      {/* ---------------- Part B: Complete Unclipped Window + Unhurried J/K Speed Flips ---------------- */}
      {inPartB ? (
        <AbsoluteFill
          style={{
            opacity: clamp(winInP * 1.4, 0, 1) * (1 - winExitP),
          }}
        >
          {/* Clean floating header above the complete window */}
          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              top: 38,
              textAlign: "center",
              fontFamily: FONTS.display,
              fontSize: 52,
              lineHeight: "60px",
              fontWeight: 600,
              letterSpacing: "-0.035em",
              color: COLORS.ink,
            }}
          >
            Built in Rust. Instant flips.
          </div>

          {/* Complete Unclipped 1344x840 macOS Window centered cleanly with generous studio margins */}
          <div
            style={{
              position: "absolute",
              left: 960 - 672,
              top: 118,
              width: 1344,
              height: 840,
              transform: `perspective(2400px) rotateY(${rotY.toFixed(2)}deg) scale(${(driftScale * flipKick * lerp(0.95, 1, winInP)).toFixed(4)})`,
              transformOrigin: "center center",
            }}
          >
            <DeviceFrame
              width={1344}
              height={840}
              appearance="light"
              chrome={{ kind: "overlay" }}
              uiScale={1344 / 1440}
              elevation="floating"
            >
              <Img
                src={staticFile(activePlate)}
                style={{ width: "100%", height: "100%", display: "block" }}
              />
            </DeviceFrame>
          </div>

          {/* Clean external dock BELOW the window (zero collision with Analyze all or any app UI!) */}
          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              bottom: 24,
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
              gap: 28,
            }}
          >
            <div style={{ display: "flex", gap: 10 }}>
              <Keycap label="J" enterAge={bf - 20} pressAge={jPressAge} fps={fps} size={64} />
              <Keycap label="K" enterAge={bf - 26} pressAge={kPressAge} fps={fps} size={64} />
            </div>
            <div
              style={{
                fontFamily: FONTS.ui,
                fontSize: 28,
                fontWeight: 600,
                color: COLORS.ink,
                letterSpacing: "-0.015em",
                minWidth: 280,
              }}
            >
              {paperName}
            </div>
          </div>
        </AbsoluteFill>
      ) : null}
    </AbsoluteFill>
  );
};
