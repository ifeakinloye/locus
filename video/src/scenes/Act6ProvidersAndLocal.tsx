import type { FC } from "react";
import { AbsoluteFill, Img, staticFile, useCurrentFrame, useVideoConfig } from "remotion";

import { WordReveal } from "../components/EditorialRail";
import {
  LimitsSampleCard,
  ProviderGlyph,
  type ProviderId,
} from "../components/ProviderTiles";
import {
  SPRING_BADGE,
  SPRING_CAMERA,
  SPRING_CARD,
  SPRING_EDITORIAL,
  SPRING_EXIT,
  clamp,
  lerp,
  springAt,
  tween,
} from "../lib/motion";
import { COLORS, FONTS, LAYOUT, SHADOWS } from "../lib/tokens";

const PROVIDERS: readonly {
  readonly id: ProviderId;
  readonly label: string;
  readonly x: number;
  readonly y: number;
  readonly delay: number;
  readonly startBlur: number;
  readonly startRot: number;
  readonly endRot: number;
}[] = [
  { id: "claude", label: "Claude", x: 460, y: 406, delay: 0, startBlur: 0, startRot: -18, endRot: -4 },
  { id: "codex", label: "Codex", x: 710, y: 332, delay: 6, startBlur: 3, startRot: -10, endRot: -1.5 },
  {
    id: "antigravity",
    label: "Antigravity",
    x: 960,
    y: 304,
    delay: 12,
    startBlur: 6,
    startRot: 0,
    endRot: 0,
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    x: 1210,
    y: 332,
    delay: 18,
    startBlur: 3,
    startRot: 10,
    endRot: 1.5,
  },
  { id: "local", label: "Local", x: 1460, y: 406, delay: 24, startBlur: 0, startRot: 18, endRot: 4 },
] as const;

/**
 * Act 6 · Cloud Providers & Mobile-Legible Apple Silicon Local Models -> "0 bytes"
 * (local f0..432 = global f2238..2670 / 37.3–44.5s).
 *
 * - Part A (0..186): Full-stage provider arc (Codex active) + clean Limits card (no disclaimer).
 * - Part B (186..332 / 2.4s): Focused, mobile-legible right-hand `Choose a model` card
 *   cropped cleanly from `P13` (x=996..2266, y=458..958 -> rendered huge at 1360x536 so
 *   every model name is razor-sharp even on a 375pt phone X feed!).
 * - Part C (332..432): Model card clears cleanly to 0% before giant sculptural "0 bytes" lands!
 */
export const Act6ProvidersAndLocal: FC = () => {
  const f = useCurrentFrame(); // 0..432
  const { fps } = useVideoConfig();

  const inPartA = f < 192;
  const inPartB = f >= 180 && f < 332;
  const inPartC = f >= 328;

  // ---- Part A: Providers & Codex Limits (0..186) ----
  const limitsP = springAt(f - 44, fps, SPRING_CARD);
  const limitsFillP = tween(f, [56, 86], [0, 1]);
  const partAExit = f >= 166 ? springAt(f - 166, fps, SPRING_EXIT, { durationInFrames: 22 }) : 0;

  // ---- Part B: Focused Mobile-Legible Local Models Card (180..332 = 2.5s!) ----
  const bf = Math.max(0, f - 180); // 0..152
  const cardInP = springAt(bf, fps, SPRING_CAMERA, { durationInFrames: 24 });
  // Clears completely to 0% before Part C "0 bytes" enters
  const cardOutP = bf >= 128 ? springAt(bf - 128, fps, SPRING_EXIT, { durationInFrames: 20 }) : 0;

  // Unhurried ~0.55s per model step (bf 0..34, 34..66, 66..98, 98+)
  const modelIdx = bf < 34 ? 0 : bf < 66 ? 1 : bf < 98 ? 2 : 3;
  const selectorY = 602 + modelIdx * 72;

  // Clean architectural crop of the inner "Choose a model" white card inside P13:
  // x=996..2266 (width 1270px), y=456..956 (height 500px) -> rendered huge at 1380x543!
  const cardW = 1380;
  const cardScale = cardW / 1270;
  const cardH = Math.round(500 * cardScale); // 543px

  // ---- Part C: Pure Full-Stage "0 bytes" Proof (332..432) ----
  const cf = Math.max(0, f - 332); // 0..100
  const zeroP = springAt(cf, fps, SPRING_EDITORIAL);
  const actOutP = cf >= 80 ? springAt(cf - 80, fps, SPRING_EXIT, { durationInFrames: 20 }) : 0;

  return (
    <AbsoluteFill>
      {/* ---------------- Part A: Full-Stage Provider Arc + Codex Limits ---------------- */}
      {inPartA ? (
        <AbsoluteFill style={{ opacity: clamp(1 - partAExit * 1.2, 0, 1), pointerEvents: "none" }}>
          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              top: 86,
              display: "flex",
              justifyContent: "center",
            }}
          >
            <WordReveal
              text="Use the AI you already have."
              age={f}
              fps={fps}
              staggerFrames={3}
              justify="center"
              color={COLORS.ink}
              fontFamily={FONTS.display}
              fontSize={74}
              lineHeight={84}
              fontWeight={600}
              letterSpacing="-0.04em"
            />
          </div>

          {PROVIDERS.map((prov) => {
            const p = springAt(f - prov.delay, fps, SPRING_BADGE);
            const isActive = prov.id === "codex" && f >= 46;
            const curY = lerp(780, prov.y, p) - (isActive ? 8 : 0);
            const curRot = lerp(prov.startRot, prov.endRot, p);
            const curBlur = prov.startBlur * (1 - clamp(p, 0, 1));

            return (
              <div
                key={prov.id}
                style={{
                  position: "absolute",
                  left: prov.x - 84,
                  top: curY - 84,
                  width: 168,
                  display: "flex",
                  flexDirection: "column",
                  alignItems: "center",
                  gap: 12,
                  opacity: clamp(p * 1.8, 0, 1),
                  transform: `rotate(${curRot.toFixed(2)}deg) scale(${lerp(0.72, isActive ? 1.04 : 1.0, p).toFixed(4)})`,
                  filter: curBlur > 0.2 ? `blur(${curBlur.toFixed(2)}px)` : undefined,
                }}
              >
                <div
                  style={{
                    width: 168,
                    height: 168,
                    borderRadius: 38,
                    background: COLORS.white,
                    border: isActive
                      ? "2px solid rgba(10, 10, 11, 0.28)"
                      : "1px solid rgba(10, 10, 11, 0.07)",
                    boxShadow: isActive ? SHADOWS.windowFloating : SHADOWS.popover,
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "center",
                  }}
                >
                  <ProviderGlyph id={prov.id} size={74} />
                </div>
                <div
                  style={{
                    fontFamily: FONTS.ui,
                    fontSize: 27,
                    fontWeight: 600,
                    color: COLORS.ink,
                    letterSpacing: "-0.015em",
                  }}
                >
                  {prov.label}
                </div>
              </div>
            );
          })}

          <div style={{ position: "absolute", left: 960 - 410, top: 598 }}>
            <LimitsSampleCard
              fillProgress={limitsFillP}
              opacity={clamp(limitsP * 1.5, 0, 1)}
              translateY={(1 - limitsP) * 38}
            />
          </div>
        </AbsoluteFill>
      ) : null}

      {/* ---------------- Part B: Large, Mobile-Legible Local Model Chooser Card ---------------- */}
      {inPartB ? (
        <AbsoluteFill
          style={{
            opacity: clamp(cardInP * 1.4, 0, 1) * clamp(1 - cardOutP * 1.15, 0, 1),
          }}
        >
          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              top: 112,
              textAlign: "center",
              fontFamily: FONTS.display,
              fontSize: 68,
              lineHeight: "76px",
              fontWeight: 600,
              letterSpacing: "-0.04em",
              color: COLORS.ink,
            }}
          >
            Or run models locally on Apple Silicon.
          </div>

          {/* Crisp, huge, 100% mobile-legible `Choose a model` card (1380x543 centered!) */}
          <div
            style={{
              position: "absolute",
              left: 960 - cardW / 2,
              top: 268,
              width: cardW,
              height: cardH,
              borderRadius: 24,
              overflow: "hidden",
              background: COLORS.white,
              border: "1px solid rgba(10,10,11,0.09)",
              boxShadow: SHADOWS.windowFloating,
              transform: `scale(${lerp(0.95, 1.0, cardInP).toFixed(4)})`,
            }}
          >
            <div
              style={{
                position: "absolute",
                left: 0,
                top: 0,
                width: 1270,
                height: 500,
                transform: `scale(${cardScale.toFixed(5)})`,
                transformOrigin: "0 0",
              }}
            >
              <Img
                src={staticFile("plates/P13-model-chooser.png")}
                style={{
                  position: "absolute",
                  left: -996,
                  top: -456,
                  width: LAYOUT.plateWidth,
                  height: LAYOUT.plateHeight,
                  maxWidth: "none",
                }}
              />
              {/* Subtle neutral hover fill stepping calmly down the 4 real catalog rows */}
              <div
                style={{
                  position: "absolute",
                  left: 1030 - 996,
                  top: selectorY - 456,
                  width: 1192,
                  height: 64,
                  borderRadius: 12,
                  background: "rgba(10, 10, 11, 0.055)",
                }}
              />
            </div>
          </div>

          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              bottom: 130,
              textAlign: "center",
              fontFamily: FONTS.ui,
              fontSize: 30,
              fontWeight: 500,
              color: COLORS.inkSoft,
            }}
          >
            Pinned SHA-256 verified weights via built-in llama-server.
          </div>
        </AbsoluteFill>
      ) : null}

      {/* ---------------- Part C: Pure Clean Full-Stage "0 bytes" (ZERO ghost card!) ---------------- */}
      {inPartC ? (
        <AbsoluteFill
          style={{
            display: "flex",
            flexDirection: "column",
            alignItems: "center",
            justifyContent: "center",
            opacity: clamp(zeroP * 1.4, 0, 1) * (1 - actOutP),
            transform: `translateY(${((1 - zeroP) * 24).toFixed(2)}px)`,
          }}
        >
          <div
            style={{
              fontFamily: FONTS.display,
              fontSize: 276,
              lineHeight: "268px",
              fontWeight: 700,
              letterSpacing: "-0.055em",
              color: COLORS.ink,
            }}
          >
            0 bytes
          </div>
          <div
            style={{
              marginTop: 24,
              fontFamily: FONTS.ui,
              fontSize: 48,
              lineHeight: "58px",
              fontWeight: 500,
              letterSpacing: "-0.02em",
              color: COLORS.inkSoft,
            }}
          >
            of your papers leave your Mac.
          </div>
          <div
            style={{
              marginTop: 18,
              fontFamily: FONTS.ui,
              fontSize: 28,
              lineHeight: "36px",
              fontWeight: 500,
              color: COLORS.inkFaint,
            }}
          >
            With a local model. Models download once.
          </div>
        </AbsoluteFill>
      ) : null}
    </AbsoluteFill>
  );
};
