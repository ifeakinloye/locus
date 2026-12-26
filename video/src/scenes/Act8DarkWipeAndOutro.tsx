import type { FC } from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame, useVideoConfig } from "remotion";

import { CanvasBackdrop } from "../components/CanvasBackdrop";
import { DeviceFrame } from "../components/DeviceFrame";
import {
  SPRING_BADGE,
  SPRING_COLLAPSE,
  SPRING_EDITORIAL,
  SPRING_SNAPPY,
  SPRING_THEME_A,
  SPRING_THEME_B,
  clamp,
  lerp,
  springAt,
  tween,
} from "../lib/motion";
import { COLORS, FONTS, SHADOWS } from "../lib/tokens";

/**
 * Act 8 · True-Neutral Dark Wipe & Iconic `$good-ui` Outro (local f0..360 = global f3000..3360 / 50.0–56.0s).
 *
 * - f0..195 (3.25s): Complete unclipped Locus window (1480x925) centered on full 1920x1080
 *   stage -> razor-thin crisp 1px neutral divider + minimal Sun/Moon circle handle (ZERO
 *   borrowed `< >` slider, ZERO muddy yellow glow!) glides smoothly across the ENTIRE frame
 *   from warm Light Mode -> TRUE-NEUTRAL CHARCOAL Dark Mode (`#0B0B0C`) with grain!
 * - f195..240 (0.75s): Snappy, decisive collapse directly into the Locus app icon (ZERO dead
 *   postage-stamp air!).
 * - f240..360 (2.0s rock-still!): Iconic true-neutral charcoal end card — Locus icon (clean
 *   shadow, ZERO fuzzy blue glow halo!), crisp Geist SemiBold `Locus`, `Open source (MIT)`,
 *   crisp blue pill `github.com/ifeakinloye/locus ↗` (zero neon halo!), spaced platform labels.
 */
export const Act8DarkWipeAndOutro: FC = () => {
  const f = useCurrentFrame(); // 0..360
  const { fps } = useVideoConfig();

  const inWipeZone = f < 195;
  const inCloser = f >= 195 && f < 244;
  const inEndCard = f >= 216;

  // ---- Whole-frame Light -> Dark vertical wipe (f30..180) ----
  // Leg A (f30..92): -40 -> 960 (pauses cleanly at center f92..118 over the amber highlight)
  // Leg B (f118..180): 960 -> 1960
  let wipeX = -40;
  if (f >= 30 && f < 118) {
    const legA = springAt(f - 30, fps, SPRING_THEME_A, { durationInFrames: 62 });
    wipeX = lerp(-40, 960, legA);
  } else if (f >= 118) {
    const legB = springAt(f - 118, fps, SPRING_THEME_B, { durationInFrames: 62 });
    wipeX = lerp(960, 1960, legB);
  }

  const wideScale = lerp(1.0, 1.012, clamp(f / 195, 0, 1));
  const winW = 1440;
  const winH = 900;
  const winX = 960 - winW / 2;
  const winY = 122;

  // ---- Snappy 0.75s Collapse Directly Into Icon (f195..240) ----
  const cf = Math.max(0, f - 195); // 0..45
  const collapseP = springAt(cf, fps, SPRING_COLLAPSE, { durationInFrames: 36 });
  const collapseOpacity = clamp(1 - tween(cf, [20, 38], [0, 1]), 0, 1);

  // ---- Iconic Still End Card (f216..360, completely settled & rock-still f275..360!) ----
  const iconP = springAt(f - 216, fps, SPRING_BADGE);
  const wordmarkP = springAt(f - 224, fps, SPRING_EDITORIAL);
  const mitP = springAt(f - 234, fps, SPRING_EDITORIAL);
  const pillP = springAt(f - 242, fps, SPRING_SNAPPY);
  const platP = springAt(f - 252, fps, SPRING_EDITORIAL);

  return (
    <AbsoluteFill>
      {/* ---------------- S17–S18: Whole-Frame Light -> True-Neutral Dark Wipe ---------------- */}
      {inWipeZone ? (
        <>
          {/* LIGHT whole-frame layer */}
          <AbsoluteFill>
            <CanvasBackdrop appearance="light" washPair="amber-sage" />
            <div
              style={{
                position: "absolute",
                left: 0,
                right: 0,
                top: 40,
                textAlign: "center",
                fontFamily: FONTS.display,
                fontSize: 52,
                lineHeight: "60px",
                fontWeight: 600,
                letterSpacing: "-0.035em",
                color: COLORS.ink,
              }}
            >
              Light to dark. Down to the grain.
            </div>
            <div
              style={{
                position: "absolute",
                left: winX,
                top: winY,
                width: winW,
                height: winH,
                transform: `scale(${wideScale.toFixed(4)})`,
                transformOrigin: "center center",
              }}
            >
              <DeviceFrame
                width={winW}
                height={winH}
                appearance="light"
                chrome={{ kind: "overlay" }}
                uiScale={1}
                elevation="floating"
              >
                <Img
                  src={staticFile("plates/light/P19-workspace.png")}
                  style={{ width: "100%", height: "100%", display: "block" }}
                />
              </DeviceFrame>
            </div>
          </AbsoluteFill>

          {/* TRUE-NEUTRAL DARK clipped layer revealed on left of wipeX */}
          {wipeX > -35 ? (
            <AbsoluteFill
              style={{
                clipPath: `inset(0 ${Math.max(0, 1920 - wipeX).toFixed(2)}px 0 0)`,
              }}
            >
              <CanvasBackdrop appearance="dark" />
              <div
                style={{
                  position: "absolute",
                  left: 0,
                  right: 0,
                  top: 40,
                  textAlign: "center",
                  fontFamily: FONTS.display,
                  fontSize: 52,
                  lineHeight: "60px",
                  fontWeight: 600,
                  letterSpacing: "-0.035em",
                  color: COLORS.bone,
                }}
              >
                Light to dark. Down to the grain.
              </div>
              <div
                style={{
                  position: "absolute",
                  left: winX,
                  top: winY,
                  width: winW,
                  height: winH,
                  transform: `scale(${wideScale.toFixed(4)})`,
                  transformOrigin: "center center",
                }}
              >
                <DeviceFrame
                  width={winW}
                  height={winH}
                  appearance="dark"
                  chrome={{ kind: "overlay" }}
                  uiScale={1}
                  elevation="floating"
                >
                  <Img
                    src={staticFile("plates/dark/P19-workspace.png")}
                    style={{ width: "100%", height: "100%", display: "block" }}
                  />
                </DeviceFrame>
              </div>
            </AbsoluteFill>
          ) : null}

          {/* Razor-thin crisp 1px neutral divider + minimal Sun/Moon circle handle (zero yellow glow, zero `< >`!) */}
          {f >= 28 && wipeX < 1955 ? (
            <>
              <div
                style={{
                  position: "absolute",
                  left: wipeX - 0.5,
                  top: 0,
                  width: 1.5,
                  height: 1080,
                  background: "rgba(244, 243, 240, 0.72)",
                  boxShadow: "0 0 8px rgba(0, 0, 0, 0.24)",
                  pointerEvents: "none",
                }}
              />
              {/* Clean Sun / Moon pill handle */}
              <div
                style={{
                  position: "absolute",
                  left: wipeX - 30,
                  top: 540 - 30,
                  width: 60,
                  height: 60,
                  borderRadius: "50%",
                  background: "#161618",
                  border: "1.5px solid rgba(255,255,255,0.22)",
                  boxShadow: SHADOWS.popover,
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "center",
                  pointerEvents: "none",
                }}
              >
                {/* Clean geometric crescent moon + sun split icon */}
                <svg width={26} height={26} viewBox="0 0 24 24" fill="none">
                  <circle cx="12" cy="12" r="8" stroke="#F4F3F0" strokeWidth="1.8" />
                  <path d="M12 4 A8 8 0 0 1 12 20 Z" fill="#F4F3F0" />
                </svg>
              </div>
            </>
          ) : null}
        </>
      ) : null}

      {/* ---------------- Snappy Collapse + True-Neutral Charcoal End Card ---------------- */}
      {!inWipeZone ? (
        <AbsoluteFill>
          <CanvasBackdrop appearance="dark" />

          {/* Crisp 0.6s collapse straight into icon center (960, 270) */}
          {inCloser && collapseOpacity > 0.01 ? (
            <div
              style={{
                position: "absolute",
                left: winX,
                top: lerp(winY, 270 - winH / 2, collapseP),
                width: winW,
                height: winH,
                opacity: collapseOpacity,
                transform: `perspective(2400px) rotateX(${lerp(0, 6, collapseP).toFixed(2)}deg) scale(${lerp(1.012, 0.14, collapseP).toFixed(4)})`,
                transformOrigin: "center center",
              }}
            >
              <DeviceFrame
                width={winW}
                height={winH}
                appearance="dark"
                chrome={{ kind: "overlay" }}
                uiScale={1}
                elevation="floating"
              >
                <Img
                  src={staticFile("plates/dark/P19-workspace.png")}
                  style={{ width: "100%", height: "100%", display: "block" }}
                />
              </DeviceFrame>
            </div>
          ) : null}

          {/* True-Neutral Charcoal End Card (ZERO fuzzy blue halos per $good-ui!) */}
          {inEndCard ? (
            <AbsoluteFill
              style={{
                display: "flex",
                flexDirection: "column",
                alignItems: "center",
              }}
            >
              {/* Crisp Locus App Icon — clean neutral shadow only, zero fuzzy neon halo */}
              <div
                style={{
                  position: "absolute",
                  left: 960 - 96,
                  top: 174,
                  width: 192,
                  height: 192,
                  opacity: clamp(iconP * 1.4, 0, 1),
                  transform: `scale(${lerp(0.86, 1.0, iconP).toFixed(4)})`,
                }}
              >
                <Img
                  src={staticFile("brand/locus-icon.svg")}
                  style={{
                    width: 192,
                    height: 192,
                    filter: "drop-shadow(0 20px 40px rgba(0, 0, 0, 0.55))",
                  }}
                />
              </div>

              {/* Sculptural Geist SemiBold Wordmark */}
              <div
                style={{
                  position: "absolute",
                  top: 404,
                  fontFamily: FONTS.display,
                  fontSize: 144,
                  lineHeight: "148px",
                  fontWeight: 600,
                  letterSpacing: "-0.05em",
                  color: COLORS.bone,
                  opacity: clamp(wordmarkP * 1.4, 0, 1),
                  transform: `translateY(${((1 - wordmarkP) * 16).toFixed(2)}px)`,
                }}
              >
                Locus
              </div>

              {/* Open source (MIT) */}
              <div
                style={{
                  position: "absolute",
                  top: 572,
                  fontFamily: FONTS.ui,
                  fontSize: 42,
                  lineHeight: "52px",
                  fontWeight: 500,
                  letterSpacing: "-0.015em",
                  color: COLORS.boneSoft,
                  opacity: clamp(mitP * 1.4, 0, 1),
                  transform: `translateY(${((1 - mitP) * 14).toFixed(2)}px)`,
                }}
              >
                Open source (MIT)
              </div>

              {/* Clean crisp pill CTA — tactile 1px top highlight + neutral depth, ZERO fuzzy neon halo */}
              <div
                style={{
                  position: "absolute",
                  top: 672,
                  width: 760,
                  height: 98,
                  borderRadius: 999,
                  background: COLORS.blue,
                  boxShadow:
                    "0 12px 28px rgba(0, 0, 0, 0.36), inset 0 1px 0 rgba(255, 255, 255, 0.22)",
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "center",
                  gap: 14,
                  fontFamily: FONTS.ui,
                  fontSize: 40,
                  fontWeight: 600,
                  letterSpacing: "-0.02em",
                  color: COLORS.white,
                  opacity: clamp(pillP * 1.5, 0, 1),
                  transform: `translateY(${((1 - pillP) * 16).toFixed(2)}px) scale(${lerp(0.95, 1.0, pillP).toFixed(4)})`,
                }}
              >
                <span>github.com/ifeakinloye/locus</span>
                <span style={{ fontSize: 36, opacity: 0.9 }}>↗</span>
              </div>

              {/* Spaced platform labels — zero separator dots */}
              <div
                style={{
                  position: "absolute",
                  top: 814,
                  display: "flex",
                  gap: 40,
                  fontFamily: FONTS.ui,
                  fontSize: 30,
                  lineHeight: "40px",
                  fontWeight: 500,
                  color: COLORS.boneSoft,
                  opacity: clamp(platP * 1.3, 0, 1),
                  transform: `translateY(${((1 - platP) * 10).toFixed(2)}px)`,
                }}
              >
                <span>macOS Apple Silicon</span>
                <span>Windows preview</span>
              </div>
            </AbsoluteFill>
          ) : null}
        </AbsoluteFill>
      ) : null}
    </AbsoluteFill>
  );
};
