import type { FC } from "react";

import { SPRING_BRACKET, clamp, springAt } from "../lib/motion";
import { COLORS, FONTS } from "../lib/tokens";

export interface LocusBracketProps {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  /** Frames since the bracket appeared (leads by 6 frames to land on beat). */
  readonly age: number;
  readonly fps: number;
  /** Optional pill tag anchored to top-right or bottom-right of the bracket. */
  readonly tag?: string;
  readonly tagPlacement?: "top-right" | "bottom-right" | "top-left";
  readonly armLength?: number;
  readonly armThickness?: number;
  readonly opacity?: number;
}

/**
 * The Locus signature mark: a crisp 3px blue selection box whose bottom-left corner
 * is anchored by the heavy rounded L-bracket from the Locus app icon.
 */
export const LocusBracket: FC<LocusBracketProps> = ({
  x,
  y,
  width,
  height,
  age,
  fps,
  tag,
  tagPlacement = "top-right",
  armLength = 56,
  armThickness = 12,
  opacity = 1,
}) => {
  const p = springAt(age, fps, SPRING_BRACKET);
  const scale = 1.055 - 0.055 * p;
  const vis = clamp(p * 1.4, 0, 1) * opacity;

  if (vis <= 0.005) return null;

  const cornerOffset = armThickness / 2;
  const tagStyle =
    tagPlacement === "top-right"
      ? { right: 0, top: -54 }
      : tagPlacement === "top-left"
        ? { left: 0, top: -54 }
        : { right: 0, bottom: -56 };

  return (
    <div
      style={{
        position: "absolute",
        left: x,
        top: y,
        width,
        height,
        opacity: vis,
        transform: `scale(${scale.toFixed(4)})`,
        transformOrigin: "center center",
        pointerEvents: "none",
      }}
    >
      {/* Hairline blue selection rectangle */}
      <div
        style={{
          position: "absolute",
          inset: 0,
          borderRadius: 10,
          border: `3px solid ${COLORS.blue}`,
          boxShadow: "0 0 0 1px rgba(37, 99, 235, 0.14)",
          boxSizing: "border-box",
        }}
      />

      {/* Heavy rounded L at bottom-left corner (echoing locus-icon.svg) */}
      <svg
        width={armLength + armThickness}
        height={armLength + armThickness}
        viewBox={`0 0 ${armLength + armThickness} ${armLength + armThickness}`}
        style={{
          position: "absolute",
          left: -cornerOffset,
          bottom: -cornerOffset,
          overflow: "visible",
        }}
      >
        <path
          d={`M ${cornerOffset} ${cornerOffset} V ${armLength - 4} Q ${cornerOffset} ${armLength + cornerOffset} ${cornerOffset + 12} ${armLength + cornerOffset} H ${armLength + cornerOffset}`}
          fill="none"
          stroke={COLORS.blue}
          strokeWidth={armThickness}
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>

      {/* Small precision ticks at top-right corner */}
      <div
        style={{
          position: "absolute",
          right: -5,
          top: -5,
          width: 10,
          height: 10,
          borderRadius: 3,
          background: COLORS.white,
          border: `2.5px solid ${COLORS.blue}`,
          boxSizing: "border-box",
        }}
      />

      {/* Optional crisp callout pill */}
      {tag ? (
        <div
          style={{
            position: "absolute",
            ...tagStyle,
            padding: "8px 18px",
            borderRadius: 999,
            background: COLORS.blue,
            color: COLORS.white,
            fontFamily: FONTS.ui,
            fontSize: 28,
            lineHeight: "32px",
            fontWeight: 600,
            letterSpacing: "-0.01em",
            whiteSpace: "nowrap",
            boxShadow: "0 6px 20px rgba(37, 99, 235, 0.30)",
          }}
        >
          {tag}
        </div>
      ) : null}
    </div>
  );
};
