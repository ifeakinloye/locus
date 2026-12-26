import type { FC } from "react";
import { AbsoluteFill, useCurrentFrame } from "remotion";

import { COLORS, type Appearance } from "../lib/tokens";

export interface CanvasBackdropProps {
  readonly appearance: Appearance;
  /** Subtle wash palette pair for light mode. */
  readonly washPair?: "amber-sage" | "sage-blue" | "amber-blue";
  /** Extra luminous center highlight behind S01 hook. */
  readonly galleryLift?: boolean;
}

const WASH_PAIRS = {
  "amber-sage": [COLORS.washAmber, COLORS.washSage],
  "sage-blue": [COLORS.washSage, COLORS.washBlue],
  "amber-blue": [COLORS.washAmber, COLORS.washBlue],
} as const;

/**
 * Lattice-inspired warm alabaster canvas with slow-drifting blurred washes,
 * or Sheet-inspired obsidian radial vignette for the dark climax and end card.
 */
export const CanvasBackdrop: FC<CanvasBackdropProps> = ({
  appearance,
  washPair = "amber-sage",
  galleryLift = false,
}) => {
  const frame = useCurrentFrame();

  if (appearance === "dark") {
    return (
      <AbsoluteFill
        style={{
          background: `radial-gradient(90% 80% at 50% 38%, ${COLORS.obsidianLift} 0%, #101012 52%, ${COLORS.obsidian} 100%)`,
        }}
      />
    );
  }

  const [washA, washB] = WASH_PAIRS[washPair];
  // Calm sub-40px chapter drift
  const driftX = Math.sin(frame / 180) * 28;
  const driftY = Math.cos(frame / 210) * 20;

  return (
    <AbsoluteFill
      style={{
        background: galleryLift
          ? `radial-gradient(110% 85% at 50% 44%, ${COLORS.gallery} 0%, ${COLORS.paper} 48%, ${COLORS.paperEdge} 100%)`
          : `radial-gradient(120% 90% at 62% 42%, ${COLORS.paper} 0%, ${COLORS.paper} 45%, ${COLORS.paperEdge} 100%)`,
        overflow: "hidden",
      }}
    >
      <div
        style={{
          position: "absolute",
          left: 340 + driftX,
          top: -180 + driftY,
          width: 1120,
          height: 820,
          borderRadius: "50%",
          background: washA,
          opacity: 0.44,
          filter: "blur(160px)",
        }}
      />
      <div
        style={{
          position: "absolute",
          right: -120 - driftX * 0.8,
          bottom: -220 - driftY * 0.8,
          width: 1050,
          height: 780,
          borderRadius: "50%",
          background: washB,
          opacity: 0.42,
          filter: "blur(160px)",
        }}
      />
    </AbsoluteFill>
  );
};
