import type { FC } from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame, useVideoConfig } from "remotion";

import { WordReveal } from "../components/EditorialRail";
import { UnhighlightReveal } from "../components/PlateStage";
import {
  EASE,
  SPRING_CAMERA,
  SPRING_EDITORIAL,
  SPRING_HIGHLIGHT,
  SPRING_SNAPPY,
  clamp,
  lerp,
  springAt,
  tween,
} from "../lib/motion";
import { COLORS, FONTS, LAYOUT, SHADOWS } from "../lib/tokens";

/**
 * Act 4 · Verified Quotes Macro Dive — The Emotional Peak (local f0..496 = global f1424..1920 / 23.7–32.0s).
 *
 * Uses the persistent shared warm studio canvas (zero black flashes, overlaps Act 3 cleanly!).
 * Centers the academic text column symmetrically inside a pure-white paper sheet (~125px
 * left AND right margins — zero words touching the right edge!) and anchors the dark
 * `p. 1 Verified in PDF` / `p. 2 Verified in PDF` pill consistently in the top-right corner.
 */
export const Act4VerifiedQuotes: FC = () => {
  const f = useCurrentFrame(); // 0..496
  const { fps } = useVideoConfig();

  const enterP = springAt(f, fps, SPRING_CAMERA, { durationInFrames: 28 });
  const slideToP2 = f >= 230 ? springAt(f - 230, fps, SPRING_CAMERA, { durationInFrames: 36 }) : 0;

  const p1AmberP = springAt(f - 22, fps, SPRING_HIGHLIGHT);
  const p1TagP = springAt(f - 44, fps, SPRING_SNAPPY);

  const p2AmberLine1P = springAt(f - 264, fps, SPRING_HIGHLIGHT);
  const p2AmberLine2P = springAt(f - 276, fps, SPRING_HIGHLIGHT);
  const p2TagP = springAt(f - 294, fps, SPRING_SNAPPY);

  const p1Drift = lerp(1.0, 1.024, tween(f, [28, 230], [0, 1], EASE.inOut));
  const p2Drift = lerp(1.0, 1.024, tween(f, [264, 468], [0, 1], EASE.inOut));

  // Smooth foreground exit ONLY (never fades backdrop -> zero black flash!)
  const exitP = f >= 468 ? springAt(f - 468, fps, SPRING_EDITORIAL, { durationInFrames: 26 }) : 0;

  // Clean symmetric 1520x696 pure-white academic paper sheet centered on 1920x1080.
  // In P09/P10, text runs from x=798..2085 (width 1287px). At scale=0.92, 1287*0.92 = 1184px,
  // leaving an exact balanced ~168px margin on BOTH left and right edges!
  const sheetW = 1520;
  const sheetH = 696;
  const scale = 0.92;
  // Text column center in plate px is (798 + 2085) / 2 = 1441.5 -> maps to sheetW / 2 = 760
  const plateOffsetX = sheetW / 2 - 1441.5 * scale;

  return (
    <AbsoluteFill style={{ opacity: 1 - exitP }}>
      {/* Centered Pure-White Academic Paper Sheet with Balanced Left/Right Margins */}
      <div
        style={{
          position: "absolute",
          left: 960 - sheetW / 2,
          top: 86,
          width: sheetW,
          height: sheetH,
          borderRadius: 22,
          background: COLORS.white,
          border: "1px solid rgba(10,10,11,0.08)",
          boxShadow: SHADOWS.windowFloating,
          overflow: "hidden",
          opacity: clamp(enterP * 1.4, 0, 1),
          transform: `scale(${lerp(0.95, 1.0, enterP).toFixed(4)})`,
        }}
      >
        {/* ---------------- Page 1 Sheet ---------------- */}
        {slideToP2 < 0.995 ? (
          <div
            style={{
              position: "absolute",
              inset: 0,
              background: COLORS.white,
              transform: `translateY(${(-slideToP2 * sheetH).toFixed(2)}px) scale(${p1Drift.toFixed(4)})`,
              transformOrigin: "center 40%",
            }}
          >
            {/* Masked strictly inside pure #FFFFFF paper (x=712..2110, y=112..650) ending cleanly below "or greater." */}
            <div
              style={{
                position: "absolute",
                left: plateOffsetX + 712 * scale,
                top: 102,
                width: (2110 - 712) * scale,
                height: 468,
                overflow: "hidden",
              }}
            >
              <div
                style={{
                  position: "absolute",
                  left: -712 * scale,
                  top: -112 * scale,
                  width: LAYOUT.plateWidth * scale,
                  height: LAYOUT.plateHeight * scale,
                }}
              >
                <div style={{ transform: `scale(${scale})`, transformOrigin: "0 0", width: LAYOUT.plateWidth, height: LAYOUT.plateHeight }}>
                  <Img
                    src={staticFile("plates/P09-quote-p1.png")}
                    style={{ width: LAYOUT.plateWidth, height: LAYOUT.plateHeight, display: "block" }}
                  />
                  <UnhighlightReveal
                    plateSrc="plates/P09-quote-p1.png"
                    x={798}
                    y={374}
                    width={510}
                    height={48}
                    progress={p1AmberP}
                    brightness={1.14}
                  />
                </div>
              </div>
            </div>

            {/* Dedicated top-right Verified pill in spotless white header band (ZERO overlap with prose!) */}
            {p1TagP > 0.01 ? (
              <div
                style={{
                  position: "absolute",
                  right: 36,
                  top: 24,
                  padding: "8px 18px",
                  borderRadius: 999,
                  background: "#141416",
                  color: COLORS.bone,
                  fontFamily: FONTS.ui,
                  fontSize: 23,
                  fontWeight: 600,
                  letterSpacing: "-0.01em",
                  display: "flex",
                  alignItems: "center",
                  gap: 10,
                  boxShadow: SHADOWS.card,
                  opacity: clamp(p1TagP * 1.4, 0, 1),
                  transform: `translateY(${((1 - p1TagP) * 8).toFixed(2)}px)`,
                }}
              >
                <span style={{ color: "#FFDA75" }}>p. 1</span>
                <span>Verified in PDF</span>
              </div>
            ) : null}
          </div>
        ) : null}

        {/* ---------------- Page 2 Sheet ---------------- */}
        {slideToP2 > 0.005 ? (
          <div
            style={{
              position: "absolute",
              inset: 0,
              background: COLORS.white,
              transform: `translateY(${((1 - slideToP2) * sheetH).toFixed(2)}px) scale(${p2Drift.toFixed(4)})`,
              transformOrigin: "center 40%",
            }}
          >
            {/* In P10, text runs x=681..2085 (center 1383) -> centered cleanly below dedicated header band */}
            <div
              style={{
                position: "absolute",
                left: sheetW / 2 - (1383 - 660) * scale,
                top: 94,
                width: (2110 - 660) * scale,
                height: 552,
                overflow: "hidden",
              }}
            >
              <div
                style={{
                  position: "absolute",
                  left: -660 * scale,
                  top: -132 * scale,
                  width: LAYOUT.plateWidth * scale,
                  height: LAYOUT.plateHeight * scale,
                }}
              >
                <div style={{ transform: `scale(${scale})`, transformOrigin: "0 0", width: LAYOUT.plateWidth, height: LAYOUT.plateHeight }}>
                  <Img
                    src={staticFile("plates/P10-quote-p2.png")}
                    style={{ width: LAYOUT.plateWidth, height: LAYOUT.plateHeight, display: "block" }}
                  />
                  <UnhighlightReveal
                    plateSrc="plates/P10-quote-p2.png"
                    x={868}
                    y={374}
                    width={1028}
                    height={48}
                    progress={p2AmberLine1P}
                    brightness={1.14}
                  />
                  <UnhighlightReveal
                    plateSrc="plates/P10-quote-p2.png"
                    x={676}
                    y={426}
                    width={104}
                    height={46}
                    progress={p2AmberLine2P}
                    brightness={1.14}
                  />
                </div>
              </div>
            </div>

            {/* Matching consistent top-right Verified pill in dedicated header band */}
            {p2TagP > 0.01 ? (
              <div
                style={{
                  position: "absolute",
                  right: 36,
                  top: 24,
                  padding: "8px 18px",
                  borderRadius: 999,
                  background: "#141416",
                  color: COLORS.bone,
                  fontFamily: FONTS.ui,
                  fontSize: 23,
                  fontWeight: 600,
                  letterSpacing: "-0.01em",
                  display: "flex",
                  alignItems: "center",
                  gap: 10,
                  boxShadow: SHADOWS.card,
                  opacity: clamp(p2TagP * 1.4, 0, 1),
                  transform: `translateY(${((1 - p2TagP) * 8).toFixed(2)}px)`,
                }}
              >
                <span style={{ color: "#FFDA75" }}>p. 2</span>
                <span>Verified in PDF</span>
              </div>
            ) : null}
          </div>
        ) : null}
      </div>

      {/* Crisp bottom editorial statement cleanly below the paper sheet */}
      <div
        style={{
          position: "absolute",
          left: 0,
          right: 0,
          bottom: 92,
          display: "flex",
          justifyContent: "center",
        }}
      >
        <WordReveal
          text="Every quote, verified in the PDF."
          age={f - 28}
          fps={fps}
          staggerFrames={3}
          justify="center"
          color={COLORS.ink}
          fontFamily={FONTS.display}
          fontSize={64}
          lineHeight={72}
          fontWeight={600}
          letterSpacing="-0.035em"
        />
      </div>
    </AbsoluteFill>
  );
};
