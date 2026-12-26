import type { CSSProperties, FC } from "react";
import { Img, staticFile } from "remotion";

import { twoAiAt } from "../lib/handoffs";
import { glide, lerp, poseTransform, ramp, type Pose } from "../lib/motion";
import { PLATE_FILES, PLATE_SIZE, type Box } from "../lib/plates";
import { APP_THEME, FONTS } from "../lib/tokens";
import { Plane } from "../three/Plane";

/**
 * The two-AI disagreement result, shared by B5 (split and hold) and B6 (turn over into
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

/** Gap between the two cards while they are still stacked on the back of the panel. */
const STACK_GAP = 16;
const STACK_OFFSET_Y = (TWO_AI_CARD.height + STACK_GAP) / 2;
/** Strip center below the card row, group coordinates. */
const STRIP_REST_Y = TWO_AI_CARD.height / 2 + 40 + DIFFERS_STRIP.height / 2;
/** Strip center before it rises: fully below the frame. */
const STRIP_START_Y = 660;
const STRIP_Z = 60;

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

export const TWO_AI_SHADOW = "0 24px 60px rgba(13, 16, 22, 0.14), 0 3px 10px rgba(13, 16, 22, 0.08)";

export interface TwoAiPose {
  /** Screen position of the group center. */
  readonly centerX: number;
  readonly centerY: number;
  readonly z: number;
  /** Y rotation of the whole result; -180 is turned away, 0 faces the viewer. */
  readonly turn: number;
  readonly rx: number;
  /** Card centers relative to the group center (mirrored for the left card). */
  readonly offsetX: number;
  readonly offsetY: number;
  readonly ryLeft: number;
  readonly ryRight: number;
  /** Strip center below the group center. */
  readonly stripY: number;
}

/** Panel center at f1950 (top left (886, 250), 742×430 at 1.15), before it turns over. */
export const PANEL_CENTER = { x: 886 + (742 * 1.15) / 2, y: 250 + (430 * 1.15) / 2, z: 60 } as const;

/**
 * The whole B5 path: turn over (1950..1998), split (1992..2034), then the shared hold.
 * From f2034 on this is exactly `twoAiAt`, so B6 starts from `twoAiPoseAt(2112)`.
 */
export function twoAiPoseAt(frame: number): TwoAiPose {
  const rest = twoAiAt(frame);
  const turnU = ramp(frame, 1950, 1998);
  // Sideways first, then up and down, so the stacked cards never cross each other.
  const splitX = ramp(frame, 1992, 2022);
  const splitY = ramp(frame, 2012, 2034);
  const lean = ramp(frame, 1992, 2034);
  // The cards angle only once they are apart; tilted while stacked, their planes cross.
  const angle = ramp(frame, 2012, 2034);

  return {
    centerX: lerp(PANEL_CENTER.x, 960, turnU),
    centerY: lerp(PANEL_CENTER.y, rest.centerY, turnU),
    // Peaks at z 220 halfway through the turn.
    z: lerp(PANEL_CENTER.z, 0, turnU) + 190 * Math.sin(Math.PI * turnU),
    turn: 180 * turnU - 180,
    rx: rest.groupRx * lean,
    offsetX: rest.offsetX * splitX,
    offsetY: STACK_OFFSET_Y * (1 - splitY),
    ryLeft: rest.ryLeft * angle,
    ryRight: rest.ryRight * angle,
    stripY: lerp(STRIP_START_Y, STRIP_REST_Y, ramp(frame, 2012, 2044, glide)),
  };
}

/** Card pose inside the group (transform origin at the card's center). */
export function twoAiCardPose(side: AiSide, pose: TwoAiPose): Pose {
  const dir = side === 1 ? -1 : 1;
  return {
    x: dir * pose.offsetX - TWO_AI_CARD.width / 2,
    y: dir * pose.offsetY - TWO_AI_CARD.height / 2,
    // Never coplanar, so overlapping shadows sort the same way on every frame.
    z: side === 1 ? 0 : 0.05,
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

export const TwoAiCards: FC<{ readonly pose: TwoAiPose }> = ({ pose }) => (
  <div style={groupStyle({ x: pose.centerX, y: pose.centerY, z: pose.z, rx: pose.rx })}>
    <div style={groupStyle({ x: 0, y: 0, ry: pose.turn })}>
      {([1, 2] as const).map((side) => (
        <Plane
          key={side}
          width={TWO_AI_CARD.width}
          height={TWO_AI_CARD.height}
          pose={twoAiCardPose(side, pose)}
          transformOrigin="50% 50%"
          borderRadius={TWO_AI_CARD.radius}
          boxShadow={TWO_AI_SHADOW}
          backfaceHidden
        >
          <TwoAiCardFace side={side} />
        </Plane>
      ))}
      {/* Mounted only once it has a path on screen; its first pose is below the frame. */}
      {pose.stripY < STRIP_START_Y ? (
        <Plane
          width={DIFFERS_STRIP.width}
          height={DIFFERS_STRIP.height}
          pose={{ x: -DIFFERS_STRIP.width / 2, y: pose.stripY - DIFFERS_STRIP.height / 2, z: STRIP_Z }}
          transformOrigin="50% 50%"
          borderRadius={DIFFERS_STRIP.radius}
          boxShadow={TWO_AI_SHADOW}
          backfaceHidden
        >
          <DiffersStripFace />
        </Plane>
      ) : null}
    </div>
  </div>
);
