import type { FC } from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame, useVideoConfig } from "remotion";

import { DeviceFrame } from "../components/DeviceFrame";
import { WordReveal } from "../components/EditorialRail";
import {
  SPRING_BRACKET,
  SPRING_COLLAPSE,
  SPRING_EXIT,
  SPRING_LOCUS_UI,
  clamp,
  lerp,
  springAt,
  tween,
} from "../lib/motion";
import { COLORS, FONTS, LAYOUT, SHADOWS } from "../lib/tokens";

/**
 * Act 5 · One-Key Human Decision (local f0..342 = global f1908..2250 / 31.8–37.5s).
 *
 * Uses the persistent shared warm studio canvas (ZERO black flash on entry or exit!).
 * Insets the Decision Island crop by 4px inside a spotless pure-white rounded pill so
 * zero plate edge seam appears, and aligns the red press overlay pixel-exact to `Exclude E`.
 */
export const Act5HumanDecision: FC = () => {
  const f = useCurrentFrame(); // 0..342
  const { fps } = useVideoConfig();

  const enterP = springAt(f, fps, SPRING_LOCUS_UI);
  const inBarHero = f < 166;
  const barOpenP = springAt(f - 6, fps, SPRING_LOCUS_UI);
  const barDropP = f >= 166 ? springAt(f - 166, fps, SPRING_COLLAPSE, { durationInFrames: 26 }) : 0;

  // Exclude E button tactile press at local f142 (global f2050!)
  const pressAge = f - 142;
  let pressDepth = 0;
  if (pressAge >= 0 && pressAge < 22) {
    pressDepth =
      pressAge < 10
        ? springAt(pressAge, fps, SPRING_BRACKET)
        : 1 - springAt(pressAge - 10, fps, SPRING_BRACKET);
  }
  const eActive = f >= 142;

  const bgBlur = inBarHero ? 24 : lerp(24, 0, barDropP);
  const bgOpacity = (inBarHero ? 0.36 : lerp(0.36, 1.0, barDropP)) * clamp(enterP * 1.4, 0, 1);

  let winPlate = "plates/P08-lindholm-after.png";
  if (f >= 234) {
    winPlate = "plates/P12-next-paper.png";
  } else if (f >= 166) {
    const idx = clamp(Math.floor((f - 166) * 0.6), 0, 39);
    winPlate = `plates/C01/C01-exclude-${String(idx).padStart(3, "0")}.png`;
  }

  // Smooth foreground exit overlapping Act 6 cleanly (eliminates 37.2s empty-cream dip!)
  const exitP = f >= 324 ? springAt(f - 324, fps, SPRING_EXIT, { durationInFrames: 24 }) : 0;

  // Inset crop inside the real pill (872..1791 x 1674..1768 = 919x94) inside spotless pure-white pill container
  const barW = 1240;
  const barH = 120;
  const scale = (barW - 12) / 919;

  return (
    <AbsoluteFill style={{ opacity: 1 - exitP }}>
      {/* Complete Unclipped Locus Window */}
      <div
        style={{
          position: "absolute",
          left: 960 - 710,
          top: 96,
          width: 1420,
          height: 888,
          opacity: bgOpacity,
          filter: bgBlur > 0.2 ? `blur(${bgBlur.toFixed(2)}px)` : undefined,
          transform: `scale(${lerp(0.96, 1.0, barDropP).toFixed(4)})`,
        }}
      >
        <DeviceFrame
          width={1420}
          height={888}
          appearance="light"
          chrome={{ kind: "overlay" }}
          uiScale={1420 / 1440}
          elevation="floating"
        >
          <Img
            src={staticFile(winPlate)}
            style={{ width: "100%", height: "100%", display: "block" }}
          />
        </DeviceFrame>
      </div>

      {/* Hero Lifted Real Decision Island (f0..176) */}
      {f < 180 ? (
        <AbsoluteFill
          style={{
            opacity: clamp(1 - tween(f, [166, 178], [0, 1]), 0, 1),
            pointerEvents: "none",
          }}
        >
          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              top: 320,
              display: "flex",
              justifyContent: "center",
            }}
          >
            <WordReveal
              text="You make the call. One key."
              age={f - 4}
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

          {/* Spotless pure-white pill container with inset crop (zero bottom edge seam!) */}
          <div
            style={{
              position: "absolute",
              left: 960 - barW / 2,
              top: 494,
              width: barW,
              height: barH,
              borderRadius: barH / 2,
              background: COLORS.white,
              overflow: "hidden",
              boxShadow: SHADOWS.windowFloating,
              border: "1px solid rgba(10,10,11,0.08)",
              transform: `scale(${lerp(0.76, 1.0, barOpenP).toFixed(4)}) translateY(${(pressDepth * 4).toFixed(2)}px)`,
              transformOrigin: "center center",
            }}
          >
            <div
              style={{
                position: "absolute",
                left: 6,
                top: 4,
                right: 6,
                bottom: 4,
                borderRadius: (barH - 8) / 2,
                overflow: "hidden",
              }}
            >
              <Img
                src={staticFile("plates/P11-island-open.png")}
                style={{
                  position: "absolute",
                  left: -872 * scale,
                  top: -1672 * scale,
                  width: LAYOUT.plateWidth * scale,
                  height: LAYOUT.plateHeight * scale,
                  maxWidth: "none",
                }}
              />
            </div>

            {/* Pixel-aligned Exclude E tactile depress tint strictly inside the button */}
            {eActive ? (
              <div
                style={{
                  position: "absolute",
                  left: 1014,
                  top: 15,
                  width: 216,
                  height: 91,
                  borderRadius: 32,
                  background: "rgba(207, 58, 58, 0.20)",
                  transform: `scale(${(1 - pressDepth * 0.05).toFixed(4)})`,
                  boxShadow: "inset 0 0 0 2px rgba(207, 58, 58, 0.55)",
                  boxSizing: "border-box",
                }}
              />
            ) : null}
          </div>

          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              top: 668,
              textAlign: "center",
              fontFamily: FONTS.ui,
              fontSize: 28,
              fontWeight: 500,
              color: COLORS.inkSoft,
              opacity: clamp(tween(f, [24, 40], [0, 1]), 0, 1),
            }}
          >
            Press I to include, U for unsure, or E to exclude.
          </div>
        </AbsoluteFill>
      ) : null}
    </AbsoluteFill>
  );
};
