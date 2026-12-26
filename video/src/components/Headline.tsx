import type { FC } from "react";

import { glide, poseTransform, ramp, smootherstep } from "../lib/motion";
import { HEADLINES, ZERO_BYTES_COPY, type HeadlineEntry } from "../lib/timeline";
import { COLORS, FONTS } from "../lib/tokens";

const AnimatedWords: FC<{
  readonly entry: HeadlineEntry;
  readonly frame: number;
}> = ({ entry, frame }) => {
  // Outgoing line rises 16px and fades over 14 frames
  const outStart = entry.outFrame - 14;
  if (frame < entry.inFrame || frame > entry.outFrame) return null;

  const outU = ramp(frame, outStart, entry.outFrame, smootherstep);
  // Keep opacity <= 0.999 so Chromium never promotes/demotes the text layer (zero 1-frame shift on fade-out!)
  const lineOpacity = Math.min(0.999, 1 - outU);
  const lineY = -16 * outU;
  if (lineOpacity <= 0.001) return null;

  const words = entry.text.split(" ");
  const isPagePaper = entry.placement === "pagePaper";
  const topY = isPagePaper ? 700 : 80;
  const color = entry.tone === "bone" ? COLORS.bone : COLORS.ink;

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        right: 0,
        top: topY,
        display: "flex",
        justifyContent: "center",
        pointerEvents: "none",
        opacity: lineOpacity,
        transform: poseTransform({ x: 0, y: lineY }),
      }}
    >
      <div
        style={{
          display: "flex",
          flexWrap: "nowrap",
          justifyContent: "center",
          gap: "0 18px",
          fontFamily: FONTS.display,
          fontSize: isPagePaper ? 60 : 64,
          lineHeight: isPagePaper ? "68px" : "74px",
          fontWeight: 600,
          letterSpacing: "-0.03em",
          color,
        }}
      >
        {words.map((word, idx) => {
          const wIn = ramp(frame, entry.inFrame + idx * 4, entry.inFrame + idx * 4 + 20, glide);
          return (
            <span
              key={`${entry.id}-${idx}`}
              style={{
                display: "inline-block",
                opacity: Math.min(0.999, wIn),
                transform: poseTransform({ x: 0, y: (1 - wIn) * 22 }),
              }}
            >
              {word}
            </span>
          );
        })}
      </div>
    </div>
  );
};

/**
 * Stacked "0 bytes" hero headline synced cleanly with the B6 light->dark edge wipe (f2448..2508).
 */
const ZeroBytesHeadline: FC<{ readonly frame: number }> = ({ frame }) => {
  const { inFrame, outFrame, wipeStart, wipeEnd, big, sub, qualifier } = ZERO_BYTES_COPY;
  if (frame < inFrame || frame > outFrame) return null;

  const inBig = ramp(frame, inFrame, inFrame + 22, glide);
  const inSub = ramp(frame, inFrame + 8, inFrame + 28, glide);
  const inQual = ramp(frame, inFrame + 14, inFrame + 32, glide);
  const outU = ramp(frame, outFrame - 14, outFrame, smootherstep);
  const blockOpacity = Math.min(0.999, 1 - outU);
  const blockY = -16 * outU;
  if (blockOpacity <= 0.001) return null;

  // Wipe edge crosses left->right from -60 to 1980
  const wipeX = -60 + (1980 - -60) * ramp(frame, wipeStart, wipeEnd, smootherstep);
  const clipLeft = Math.max(0, Math.min(1920, wipeX));

  const renderStack = (tone: "ink" | "bone") => {
    const primary = tone === "bone" ? COLORS.bone : COLORS.ink;
    const secondary = tone === "bone" ? COLORS.boneSoft : COLORS.inkSoft;
    const faint = tone === "bone" ? "rgba(244, 243, 240, 0.58)" : COLORS.inkFaint;

    return (
      <div
        style={{
          position: "absolute",
          left: 0,
          right: 0,
          top: 52,
          display: "flex",
          flexDirection: "column",
          alignItems: "center",
          textAlign: "center",
          opacity: blockOpacity,
          transform: poseTransform({ x: 0, y: blockY }),
        }}
      >
        <div
          style={{
            fontFamily: FONTS.display,
            fontSize: 132,
            lineHeight: "126px",
            fontWeight: 700,
            letterSpacing: "-0.025em",
            color: primary,
            opacity: inBig,
            transform: poseTransform({ x: 0, y: (1 - inBig) * 24 }),
          }}
        >
          {big}
        </div>
        <div
          style={{
            marginTop: 10,
            fontFamily: FONTS.ui,
            fontSize: 44,
            lineHeight: "52px",
            fontWeight: 500,
            letterSpacing: "-0.02em",
            color: secondary,
            opacity: inSub,
            transform: poseTransform({ x: 0, y: (1 - inSub) * 18 }),
          }}
        >
          {sub}
        </div>
        <div
          style={{
            marginTop: 8,
            fontFamily: FONTS.ui,
            fontSize: 28,
            lineHeight: "34px",
            fontWeight: 500,
            color: faint,
            opacity: inQual,
            transform: poseTransform({ x: 0, y: (1 - inQual) * 14 }),
          }}
        >
          {qualifier}
        </div>
      </div>
    );
  };

  return (
    <div style={{ position: "absolute", inset: 0, pointerEvents: "none" }}>
      {/* Light-side ink text */}
      <div style={{ position: "absolute", inset: 0, clipPath: `inset(0 0 0 ${clipLeft.toFixed(2)}px)` }}>
        {renderStack("ink")}
      </div>
      {/* Dark-side bone text */}
      <div
        style={{
          position: "absolute",
          inset: 0,
          clipPath: `inset(0 ${(1920 - clipLeft).toFixed(2)}px 0 0)`,
        }}
      >
        {renderStack("bone")}
      </div>
    </div>
  );
};

/**
 * Single authoritative Headline layer driven purely by `timeline.ts`.
 */
export const Headline: FC<{ readonly frame: number }> = ({ frame }) => {
  return (
    <div style={{ position: "absolute", inset: 0, pointerEvents: "none", zIndex: 40 }}>
      {HEADLINES.map((entry) => (
        <AnimatedWords key={entry.id} entry={entry} frame={frame} />
      ))}
      <ZeroBytesHeadline frame={frame} />
    </div>
  );
};
