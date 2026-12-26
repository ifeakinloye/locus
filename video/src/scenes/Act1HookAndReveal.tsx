import type { FC } from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame, useVideoConfig } from "remotion";

import { DeviceFrame } from "../components/DeviceFrame";
import {
  EASE,
  SPRING_EDITORIAL,
  SPRING_EXIT,
  SPRING_HIGHLIGHT,
  SPRING_WINDOW_3D,
  clamp,
  lerp,
  springAt,
  tween,
} from "../lib/motion";
import { COLORS, FONTS, HIGHLIGHTS } from "../lib/tokens";

/**
 * Act 1 · Scroll-Stopping Hook & Unbroken Continuous Window Reveal (f0..424 / 0.0–7.0s).
 *
 * Frame 0 immediately showcases BOTH iconic Geist typography ("Full-text systematic reviews,
 * finally native." with clean amber highlight) AND the top horizon of the real native macOS
 * Locus window — which then glides smoothly upward in ONE continuous 3D camera move into
 * the full-stage 1480x925 hero reveal! Zero empty-screen cut.
 */
export const Act1HookAndReveal: FC = () => {
  const f = useCurrentFrame(); // 0..424
  const { fps } = useVideoConfig();

  // Continuous camera transition: hook holds cleanly f0..136 -> window rises smoothly f136..210
  const riseP = f >= 136 ? springAt(f - 136, fps, SPRING_WINDOW_3D, { durationInFrames: 68 }) : 0;

  // Hook typography gently ascends and clears as the window takes over center stage
  const hookY = -riseP * 240;
  const hookOpacity = clamp(1 - tween(f, [136, 174], [0, 1]), 0, 1);
  const hookBlur = tween(f, [140, 174], [0, 8]);

  // Subtle shimmer across the completed amber band on f24..82 (frame 0 is already crisp & complete!)
  const shimmerX = tween(f, [24, 84], [-20, 120], EASE.inOut);
  const showShimmer = f >= 24 && f <= 84;

  // Real Locus window: peeks cleanly at bottom horizon on frame 0 (top=816, tilted 14deg) ->
  // rises smoothly into full-stage hero (top=52, flat 0deg) with calm breathing drift!
  const winTop = lerp(824, 52, riseP);
  const winRotX = lerp(14, 0, riseP);
  const winRotY = lerp(-4, 0, riseP);
  const idleDrift = lerp(1.0, 1.018, tween(f, [215, 386], [0, 1], EASE.inOut));
  const winScale = lerp(0.92, 1.0, riseP) * idleDrift;

  // Diagonal reflection sheen across the settled window (f210..268)
  const sweepT = tween(f, [210, 268], [-0.35, 1.35], EASE.inOut);
  const showSweep = f >= 210 && f <= 268;

  // Smooth foreground exit overlapping Act 2 cleanly (f398..424)
  const actExitP = f >= 398 ? springAt(f - 398, fps, SPRING_EXIT, { durationInFrames: 24 }) : 0;

  // Quiet caption below the hero window once settled
  const subP = springAt(f - 218, fps, SPRING_EDITORIAL);
  const subOpacity = clamp(subP * 1.25, 0, 1) * (1 - actExitP);

  return (
    <AbsoluteFill>
      {/* ---------------- Hook Typography (Frame 0 Scroll-Stopper) ---------------- */}
      {hookOpacity > 0.01 ? (
        <div
          style={{
            position: "absolute",
            left: 0,
            right: 0,
            top: 112,
            display: "flex",
            flexDirection: "column",
            alignItems: "center",
            opacity: hookOpacity,
            transform: `translateY(${hookY.toFixed(2)}px)`,
            filter: hookBlur > 0.15 ? `blur(${hookBlur.toFixed(2)}px)` : undefined,
          }}
        >
          <div style={{ marginBottom: 34 }}>
            <Img
              src={staticFile("brand/locus-icon.svg")}
              style={{
                width: 124,
                height: 124,
                display: "block",
                filter: "drop-shadow(0 14px 28px rgba(13, 16, 22, 0.14))",
              }}
            />
          </div>

          <div
            style={{
              fontFamily: FONTS.display,
              fontSize: 102,
              lineHeight: "110px",
              fontWeight: 600,
              letterSpacing: "-0.045em",
              color: COLORS.ink,
              textAlign: "center",
            }}
          >
            Full-text systematic reviews,
          </div>

          <div
            style={{
              position: "relative",
              marginTop: 10,
              padding: "4px 26px 8px",
              borderRadius: 14,
              background: HIGHLIGHTS.amber,
              overflow: "hidden",
            }}
          >
            <div
              style={{
                position: "relative",
                zIndex: 1,
                fontFamily: FONTS.display,
                fontSize: 102,
                lineHeight: "110px",
                fontWeight: 600,
                letterSpacing: "-0.045em",
                color: COLORS.ink,
              }}
            >
              finally native.
            </div>
            {showShimmer ? (
              <div
                style={{
                  position: "absolute",
                  inset: 0,
                  background: `linear-gradient(110deg, transparent ${(shimmerX - 18).toFixed(1)}%, rgba(255,255,255,0.45) ${shimmerX.toFixed(1)}%, transparent ${(shimmerX + 18).toFixed(1)}%)`,
                  pointerEvents: "none",
                }}
              />
            ) : null}
          </div>

          <div
            style={{
              marginTop: 26,
              fontFamily: FONTS.ui,
              fontSize: 30,
              lineHeight: "40px",
              fontWeight: 500,
              letterSpacing: "-0.015em",
              color: COLORS.inkSoft,
              opacity: clamp(springAt(f - 10, fps, SPRING_HIGHLIGHT), 0, 1),
            }}
          >
            Built in Rust with GPUI for macOS.
          </div>
        </div>
      ) : null}

      {/* ---------------- Unbroken Rising Real Locus Window (Present from Frame 0!) ---------------- */}
      <div
        style={{
          position: "absolute",
          left: 960 - 740,
          top: winTop,
          width: 1480,
          height: 925,
          opacity: 1 - actExitP,
          transform: `perspective(2400px) rotateX(${winRotX.toFixed(3)}deg) rotateY(${winRotY.toFixed(3)}deg) scale(${(winScale * lerp(1, 0.96, actExitP)).toFixed(4)})`,
          transformOrigin: "center top",
        }}
      >
        <DeviceFrame
          width={1480}
          height={925}
          appearance="light"
          chrome={{ kind: "overlay" }}
          uiScale={1480 / 1440}
          elevation="floating"
          reflection={0.35}
        >
          <Img
            src={staticFile("plates/P01-lindholm-before.png")}
            style={{ width: "100%", height: "100%", display: "block" }}
          />
          {showSweep ? (
            <div
              style={{
                position: "absolute",
                inset: 0,
                background: `linear-gradient(112deg, transparent ${(sweepT * 100 - 16).toFixed(1)}%, rgba(255,255,255,0.34) ${(sweepT * 100).toFixed(1)}%, transparent ${(sweepT * 100 + 16).toFixed(1)}%)`,
                pointerEvents: "none",
              }}
            />
          ) : null}
        </DeviceFrame>
      </div>

      {/* Quiet caption below settled hero window */}
      <div
        style={{
          position: "absolute",
          left: 0,
          right: 0,
          bottom: 34,
          textAlign: "center",
          fontFamily: FONTS.ui,
          fontSize: 30,
          fontWeight: 500,
          letterSpacing: "-0.015em",
          color: COLORS.inkSoft,
          opacity: subOpacity,
          transform: `translateY(${((1 - subP) * 10).toFixed(2)}px)`,
        }}
      >
        Locus — Native full-text screening workspace
      </div>
    </AbsoluteFill>
  );
};
