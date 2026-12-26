import type { FC } from "react";

import { SPRING_EDITORIAL, SPRING_EXIT, clamp, springAt } from "../lib/motion";
import { COLORS, FONTS, LAYOUT, type Appearance } from "../lib/tokens";

export interface LegendItem {
  readonly label: string;
  readonly color: string;
  readonly active: boolean;
}

export interface EditorialRailProps {
  readonly title: string;
  readonly caption: string;
  /** Frames since this chapter started (drives title entrance). */
  readonly chapterAge: number;
  /** Frames since the current caption started (drives word-by-word entrance). */
  readonly captionAge: number;
  /** Optional previous caption exiting cleanly during caption swaps. */
  readonly exitingCaption?: string;
  readonly fps: number;
  readonly appearance?: Appearance;
  /** Optional quiet legend items (e.g. S05 keyword colors — no pill borders). */
  readonly legend?: readonly LegendItem[];
  /** Optional quiet plain-text qualifier at foot of rail (no pill box). */
  readonly qualifier?: string;
  readonly qualifierOpacity?: number;
  readonly opacity?: number;
}

/** Word-by-word blur-rise reveal matching Sheet & Lattice cadence. */
export const WordReveal: FC<{
  readonly text: string;
  readonly age: number;
  readonly fps: number;
  readonly staggerFrames?: number;
  readonly delayFrames?: number;
  readonly color: string;
  readonly fontFamily: string;
  readonly fontSize: number;
  readonly lineHeight: number;
  readonly fontWeight: number;
  readonly letterSpacing?: string;
  readonly justify?: "flex-start" | "center";
}> = ({
  text,
  age,
  fps,
  staggerFrames = 3,
  delayFrames = 0,
  color,
  fontFamily,
  fontSize,
  lineHeight,
  fontWeight,
  letterSpacing = "-0.02em",
  justify = "flex-start",
}) => {
  const words = text.split(" ");
  return (
    <div
      style={{
        display: "flex",
        flexWrap: "wrap",
        justifyContent: justify,
        columnGap: fontSize * 0.24,
        rowGap: 2,
        fontFamily,
        fontSize,
        lineHeight: `${lineHeight}px`,
        fontWeight,
        letterSpacing,
        color,
      }}
    >
      {words.map((word, index) => {
        const p = springAt(age, fps, SPRING_EDITORIAL, {
          delay: delayFrames + index * staggerFrames,
        });
        const y = (1 - p) * 16;
        const blur = (1 - p) * 7;
        return (
          <span
            key={`${index}-${word}`}
            style={{
              display: "inline-block",
              opacity: clamp(p * 1.2, 0, 1),
              transform: `translateY(${y.toFixed(2)}px)`,
              filter: blur > 0.15 ? `blur(${blur.toFixed(2)}px)` : undefined,
            }}
          >
            {word}
          </span>
        );
      })}
    </div>
  );
};

/**
 * Quiet, minimal `$good-ui` editorial rail (x=80, width=384, vertically centered).
 * Zero eyebrow labels, zero zero-padded counters ("01 / 04"), zero choppy progress stubs —
 * just sculptural Geist SemiBold typography + crisp Inter detail + open breathing room.
 */
export const EditorialRail: FC<EditorialRailProps> = ({
  title,
  caption,
  chapterAge,
  captionAge,
  exitingCaption,
  fps,
  appearance = "light",
  legend,
  qualifier,
  qualifierOpacity = 0,
  opacity = 1,
}) => {
  const dark = appearance === "dark";
  const ink = dark ? COLORS.bone : COLORS.ink;
  const inkSoft = dark ? COLORS.boneSoft : COLORS.inkSoft;
  const inkFaint = dark ? "rgba(244, 241, 234, 0.42)" : COLORS.inkFaint;

  const titleP = springAt(chapterAge, fps, SPRING_EDITORIAL, { delay: 2 });
  const titleY = (1 - titleP) * 18;
  const titleBlur = (1 - titleP) * 6;

  const exitP = exitingCaption ? springAt(captionAge, fps, SPRING_EXIT, { durationInFrames: 9 }) : 1;

  return (
    <div
      style={{
        position: "absolute",
        left: LAYOUT.railX,
        top: 0,
        width: LAYOUT.railWidth,
        height: 1080,
        opacity,
        pointerEvents: "none",
      }}
    >
      <div
        style={{
          position: "absolute",
          left: 0,
          right: 0,
          top: 540,
          transform: "translateY(-54%)",
          display: "flex",
          flexDirection: "column",
        }}
      >
        {/* Sculptural Geist SemiBold chapter word — zero eyebrow, zero counter */}
        <div
          style={{
            fontFamily: FONTS.display,
            fontSize: 84,
            lineHeight: "88px",
            fontWeight: 600,
            letterSpacing: "-0.04em",
            color: ink,
            marginBottom: 20,
            opacity: clamp(titleP * 1.25, 0, 1),
            transform: `translateY(${titleY.toFixed(2)}px)`,
            filter: titleBlur > 0.15 ? `blur(${titleBlur.toFixed(2)}px)` : undefined,
          }}
        >
          {title}
        </div>

        {/* Clean plain caption with crisp cross-exit */}
        <div style={{ position: "relative", minHeight: 148 }}>
          {exitingCaption && captionAge < 11 ? (
            <div
              style={{
                position: "absolute",
                inset: 0,
                fontFamily: FONTS.ui,
                fontSize: 38,
                lineHeight: "48px",
                fontWeight: 500,
                letterSpacing: "-0.015em",
                color: inkSoft,
                opacity: clamp(1 - exitP, 0, 1),
                transform: `translateY(${(-exitP * 10).toFixed(2)}px)`,
                filter: exitP > 0.05 ? `blur(${(exitP * 5).toFixed(2)}px)` : undefined,
              }}
            >
              {exitingCaption}
            </div>
          ) : null}
          <WordReveal
            text={caption}
            age={captionAge}
            fps={fps}
            delayFrames={exitingCaption ? 3 : 5}
            staggerFrames={3}
            color={inkSoft}
            fontFamily={FONTS.ui}
            fontSize={38}
            lineHeight={48}
            fontWeight={500}
            letterSpacing="-0.015em"
          />
        </div>

        {/* Optional quiet dot legend (no borders, no pill boxes) */}
        {legend && legend.length > 0 ? (
          <div style={{ display: "flex", flexDirection: "column", gap: 14, marginTop: 20 }}>
            {legend.map((item) => (
              <div
                key={item.label}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 12,
                  fontFamily: FONTS.ui,
                  fontSize: 28,
                  lineHeight: "34px",
                  fontWeight: 500,
                  color: item.active ? ink : inkFaint,
                  opacity: item.active ? 1 : 0.35,
                }}
              >
                <span
                  style={{
                    width: 12,
                    height: 12,
                    borderRadius: "50%",
                    background: item.color,
                    flexShrink: 0,
                  }}
                />
                <span>{item.label}</span>
              </div>
            ))}
          </div>
        ) : null}
      </div>

      {/* Quiet plain-text qualifier at foot of rail (inside safe y <= 980) */}
      {qualifier && qualifierOpacity > 0.01 ? (
        <div
          style={{
            position: "absolute",
            left: 0,
            right: 0,
            bottom: 108,
            fontFamily: FONTS.ui,
            fontSize: 26,
            lineHeight: "34px",
            fontWeight: 500,
            color: inkFaint,
            opacity: qualifierOpacity,
          }}
        >
          {qualifier}
        </div>
      ) : null}
    </div>
  );
};
