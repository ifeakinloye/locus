import type { CSSProperties, FC } from "react";
import { Img, staticFile } from "remotion";

import { twoAiAt } from "../lib/handoffs";
import { clamp, glide, lerp, poseTransform, ramp, smootherstep, type Pose } from "../lib/motion";
import { PLATE_FILES, PLATE_SIZE, type Box } from "../lib/plates";
import { APP_THEME, FONTS } from "../lib/tokens";
import { Plane } from "../three/Plane";

/**
 * The two-AI disagreement result, shared by B5 (peel apart and hold) and B6 (turn over into
 * provider tiles). The faces carry no transform of their own, so both beats draw the
 * same pixels at f2112.
 */

export const TWO_AI_CARD = { width: 780, height: 300, radius: 28 } as const;
export const DIFFERS_STRIP = { width: 1080, height: 92, radius: 28 } as const;

/** Plate pixels to card pixels. Faces are laid out at this size, never CSS-scaled up. */
const TEXT_SCALE = 1.45;
/** Sampled from P14's right panel. */
const PANEL_FILL = APP_THEME.light.tray;

export type AiSide = 1 | 2;

/** Strip center below the card row, group coordinates. */
const STRIP_REST_Y = TWO_AI_CARD.height / 2 + 40 + DIFFERS_STRIP.height / 2;
const STRIP_Z = 60;
/** Width the strip opens from. */
const STRIP_SEED_WIDTH = 320;
/** AI 2's depth while it is still tucked behind AI 1. */
const TUCK_Z = -18;

/*
 * Plate regions on P14. All of them start right of, or below, the "Screener 1"
 * (2160, 236, 126, 28) and "Screener 2" (2160, 339, 126, 28) labels, so those pixels are
 * never drawn and only the panel fill sits where they were. The app's own label is
 * replaced by "AI 1" / "AI 2", set in DOM text on the same line.
 */
const ROWS = {
  1: {
    verdict: { x: 2286, y: 232, width: 100, height: 40 },
    reason: { x: 2158, y: 272, width: 386, height: 48 },
    labelCenterY: 250.5,
  },
  2: {
    verdict: { x: 2286, y: 335, width: 100, height: 40 },
    reason: { x: 2158, y: 374, width: 504, height: 48 },
    labelCenterY: 353.5,
  },
} as const;

const STRIP_CROP: Box = { x: 2165, y: 455, width: 700, height: 40 };

/** Plate x of the "Screener" labels' left edge: where "AI n" starts. */
const LABEL_X = 2165;
const CARD_PAD_X = 37;
/** Top and bottom of the two text rows in plate pixels, used to center them in the card. */
const BLOCK_HEIGHT = 86;

const PlateCrop: FC<{
  readonly crop: Box;
  readonly left: number;
  readonly top: number;
  readonly scale: number;
}> = ({ crop, left, top, scale }) => (
  <div
    style={{
      position: "absolute",
      left,
      top,
      width: crop.width * scale,
      height: crop.height * scale,
      overflow: "hidden",
    }}
  >
    <Img
      src={staticFile(PLATE_FILES.p14)}
      style={{
        position: "absolute",
        left: -crop.x * scale,
        top: -crop.y * scale,
        width: PLATE_SIZE.width * scale,
        height: PLATE_SIZE.height * scale,
        maxWidth: "none",
        display: "block",
      }}
    />
  </div>
);

const faceStyle = (width: number, height: number, radius: number): CSSProperties => ({
  position: "absolute",
  left: 0,
  top: 0,
  width,
  height,
  borderRadius: radius,
  overflow: "hidden",
  background: PANEL_FILL,
});

/** A hairline drawn over the crops, so it never shifts their layout. */
const Rim: FC<{ readonly radius: number }> = ({ radius }) => (
  <div
    style={{
      position: "absolute",
      inset: 0,
      borderRadius: radius,
      border: "1px solid rgba(0, 0, 0, 0.10)",
      boxSizing: "border-box",
    }}
  />
);

/** One model's verdict, 780×300. "AI 1" is Exclude (p. 1), "AI 2" is Include (p. 2). */
export const TwoAiCardFace: FC<{ readonly side: AiSide }> = ({ side }) => {
  const row = ROWS[side];
  // Plate row 1 starts at y 236; row 2 sits 103 plate px lower.
  const originY = side === 1 ? 236 : 339;
  const top = (TWO_AI_CARD.height - BLOCK_HEIGHT * TEXT_SCALE) / 2;
  const atX = (plateX: number) => CARD_PAD_X + (plateX - LABEL_X) * TEXT_SCALE;
  const atY = (plateY: number) => top + (plateY - originY) * TEXT_SCALE;
  const lineHeight = 40 * TEXT_SCALE;

  return (
    <div style={faceStyle(TWO_AI_CARD.width, TWO_AI_CARD.height, TWO_AI_CARD.radius)}>
      <div
        style={{
          position: "absolute",
          left: atX(LABEL_X),
          top: atY(row.labelCenterY) - lineHeight / 2,
          fontFamily: FONTS.ui,
          fontSize: 27 * TEXT_SCALE,
          lineHeight: `${lineHeight}px`,
          fontWeight: 600,
          color: APP_THEME.light.text,
          whiteSpace: "nowrap",
        }}
      >
        {`AI ${side}`}
      </div>
      {/* The verdict crop starts 8 plate px before its first glyph, 66 px after the label. */}
      <PlateCrop crop={row.verdict} left={atX(LABEL_X + 58)} top={atY(row.verdict.y)} scale={TEXT_SCALE} />
      <PlateCrop crop={row.reason} left={atX(row.reason.x)} top={atY(row.reason.y)} scale={TEXT_SCALE} />
      <Rim radius={TWO_AI_CARD.radius} />
    </div>
  );
};

/** "Ages 12 to 17 … Differs", the one criterion the models disagree on. */
export const DiffersStripFace: FC = () => (
  <div style={faceStyle(DIFFERS_STRIP.width, DIFFERS_STRIP.height, DIFFERS_STRIP.radius)}>
    <PlateCrop
      crop={STRIP_CROP}
      left={(DIFFERS_STRIP.width - STRIP_CROP.width * TEXT_SCALE) / 2}
      top={(DIFFERS_STRIP.height - STRIP_CROP.height * TEXT_SCALE) / 2}
      scale={TEXT_SCALE}
    />
    <Rim radius={DIFFERS_STRIP.radius} />
  </div>
);

const shadowAt = (alpha: number): string =>
  `0 24px 60px rgba(13, 16, 22, ${0.14 * alpha}), 0 3px 10px rgba(13, 16, 22, ${0.08 * alpha})`;

export const TWO_AI_SHADOW = shadowAt(1);

export interface TwoAiPose {
  /** Screen y of the group center; x is the frame center. */
  readonly centerY: number;
  readonly rx: number;
  /** Card centers left and right of the group center. */
  readonly offsetX: number;
  readonly ryLeft: number;
  readonly ryRight: number;
  /** Depth of the AI 2 card: behind AI 1 until the two no longer overlap. */
  readonly zRight: number;
  /** 0 to 1: AI 2's shadow, which would double AI 1's while they are stacked. */
  readonly shadowRight: number;
  /** Strip center below the group center. */
  readonly stripY: number;
  /** 0 to 1: the strip opening from its center. */
  readonly stripOpen: number;
  readonly stripOpacity: number;
}

/**
 * The B5 path from the stacked pair (f1996): peel apart (1996..2034), then the shared hold.
 * From f2044 on this is exactly `twoAiAt`, so B6 starts from `twoAiPoseAt(2112)`.
 */
export function twoAiPoseAt(frame: number): TwoAiPose {
  const rest = twoAiAt(frame);
  const offsetX = rest.offsetX * ramp(frame, 1996, 2034, glide);
  // The cards angle by how far apart they are, not by time: tilted while they still
  // overlap, their planes would cross.
  const angle = smootherstep(clamp((offsetX - 260) / (rest.offsetX - 260), 0, 1));
  // AI 2 comes level once the cards are clear of each other (offset >= half a card).
  const level = smootherstep(
    clamp((offsetX - TWO_AI_CARD.width / 2) / (rest.offsetX - TWO_AI_CARD.width / 2), 0, 1),
  );

  return {
    centerY: rest.centerY,
    rx: rest.groupRx * ramp(frame, 1996, 2034),
    offsetX,
    ryLeft: rest.ryLeft * angle,
    ryRight: rest.ryRight * angle,
    zRight: lerp(TUCK_Z, 0.05, level),
    shadowRight: clamp(offsetX / 300, 0, 1),
    stripY: STRIP_REST_Y - 24 * (1 - ramp(frame, 2010, 2044, glide)),
    stripOpen: ramp(frame, 2010, 2044, glide),
    stripOpacity: ramp(frame, 2010, 2024),
  };
}

/** Card pose inside the group (transform origin at the card's center). */
export function twoAiCardPose(side: AiSide, pose: TwoAiPose): Pose {
  const dir = side === 1 ? -1 : 1;
  return {
    x: dir * pose.offsetX - TWO_AI_CARD.width / 2,
    y: -TWO_AI_CARD.height / 2,
    // Never coplanar, so overlapping shadows sort the same way on every frame.
    z: side === 1 ? 0 : pose.zRight,
    ry: side === 1 ? pose.ryLeft : pose.ryRight,
  };
}

/** A zero-size 3D group. No opacity, clip or overflow here: it must stay `preserve-3d`. */
const groupStyle = (pose: Pose): CSSProperties => ({
  position: "absolute",
  left: 0,
  top: 0,
  width: 0,
  height: 0,
  transformStyle: "preserve-3d",
  transformOrigin: "0 0",
  transform: poseTransform(pose),
});

/** The "Differs" pill widening from its center; fully open it is just its face. */
const DiffersStrip: FC<{ readonly pose: TwoAiPose }> = ({ pose }) => {
  const width = lerp(STRIP_SEED_WIDTH, DIFFERS_STRIP.width, pose.stripOpen);
  // The row arrives once the pill is wide enough to hold most of it.
  const row = ramp(pose.stripOpen, 0.7, 1);

  return (
    <Plane
      width={width}
      height={DIFFERS_STRIP.height}
      pose={{ x: -width / 2, y: pose.stripY - DIFFERS_STRIP.height / 2, z: STRIP_Z }}
      transformOrigin="50% 50%"
      borderRadius={DIFFERS_STRIP.radius}
      boxShadow={TWO_AI_SHADOW}
      opacity={pose.stripOpacity}
      background={PANEL_FILL}
      backfaceHidden
    >
      {row > 0 ? (
        <div
          style={{
            position: "absolute",
            left: (width - DIFFERS_STRIP.width) / 2,
            top: 0,
            opacity: row,
          }}
        >
          <DiffersStripFace />
        </div>
      ) : null}
      {pose.stripOpen < 1 ? <Rim radius={DIFFERS_STRIP.radius} /> : null}
    </Plane>
  );
};

export const TwoAiCards: FC<{ readonly pose: TwoAiPose }> = ({ pose }) => (
  <div style={groupStyle({ x: 960, y: pose.centerY, rx: pose.rx })}>
    {([1, 2] as const).map((side) => (
      <Plane
        key={side}
        width={TWO_AI_CARD.width}
        height={TWO_AI_CARD.height}
        pose={twoAiCardPose(side, pose)}
        transformOrigin="50% 50%"
        borderRadius={TWO_AI_CARD.radius}
        boxShadow={side === 1 ? TWO_AI_SHADOW : shadowAt(pose.shadowRight)}
        backfaceHidden
      >
        <TwoAiCardFace side={side} />
      </Plane>
    ))}
    {pose.stripOpacity > 0 ? <DiffersStrip pose={pose} /> : null}
  </div>
);
