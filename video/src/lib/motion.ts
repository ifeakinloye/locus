/**
 * Motion primitives: spring presets, easing, a focal-point camera and a scripted cursor.
 * Everything is a pure function of the frame, so any frame renders identically in isolation.
 */
import type { CSSProperties } from "react";
import { Easing, interpolate, spring, type SpringConfig } from "remotion";

import { VIDEO } from "./video";

// ---------------------------------------------------------------------------
// Springs
// ---------------------------------------------------------------------------

type SpringPreset = Readonly<SpringConfig>;

/** Buttons, chips, toggles: fast with about 1% overshoot. */
export const SPRING_SNAPPY: SpringPreset = {
  damping: 22,
  stiffness: 260,
  mass: 0.7,
  overshootClamping: false,
};

/** Headlines and large blocks: calm, no overshoot. */
export const SPRING_EDITORIAL: SpringPreset = {
  damping: 24,
  stiffness: 130,
  mass: 1,
  overshootClamping: false,
};

/** Camera moves: heavy and overdamped, so the frame never bounces. */
export const SPRING_CAMERA: SpringPreset = {
  damping: 24,
  stiffness: 90,
  mass: 1.2,
  overshootClamping: false,
};

/** Masks and wipes: decisive and clamped, so an edge never passes its target. */
export const SPRING_WIPE: SpringPreset = {
  damping: 32,
  stiffness: 210,
  mass: 0.9,
  overshootClamping: true,
};

/** Cards entering: about 3% overshoot. */
export const SPRING_CARD: SpringPreset = {
  damping: 18,
  stiffness: 170,
  mass: 0.85,
  overshootClamping: false,
};

/** Mirrors Locus's own Dynamic Island spring (`crates/locus-app/src/island.rs`). */
export const SPRING_LOCUS_UI: SpringPreset = {
  damping: 36,
  stiffness: 420,
  mass: 1.0,
  overshootClamping: false,
};

/** Hero window 3D settle. */
export const SPRING_WINDOW_3D: SpringPreset = {
  damping: 17,
  stiffness: 92,
  mass: 1.1,
  overshootClamping: false,
};

/** Card fan out. */
export const SPRING_FAN: SpringPreset = {
  damping: 20,
  stiffness: 210,
  mass: 0.9,
  overshootClamping: false,
};

/** Cards returning into the window list. */
export const SPRING_COLLAPSE: SpringPreset = {
  damping: 29,
  stiffness: 240,
  mass: 1.0,
  overshootClamping: true,
};

/** Locus bracket & keycap snap. */
export const SPRING_BRACKET: SpringPreset = {
  damping: 30,
  stiffness: 520,
  mass: 0.8,
  overshootClamping: false,
};

/** Provider tiles — the liveliest spring in the film. */
export const SPRING_BADGE: SpringPreset = {
  damping: 18,
  stiffness: 230,
  mass: 0.8,
  overshootClamping: false,
};

/** Verdict rows landing on beats. */
export const SPRING_VERDICT: SpringPreset = {
  damping: 28,
  stiffness: 420,
  mass: 0.8,
  overshootClamping: false,
};

/** Clamped amber evidence highlight sweep. */
export const SPRING_HIGHLIGHT: SpringPreset = {
  damping: 24,
  stiffness: 120,
  mass: 1.0,
  overshootClamping: true,
};

/** Whole-frame Light -> Dark wipe, first leg (to center pause). */
export const SPRING_THEME_A: SpringPreset = {
  damping: 17,
  stiffness: 64,
  mass: 1.1,
  overshootClamping: true,
};

/** Whole-frame Light -> Dark wipe, second leg (center -> off-screen). */
export const SPRING_THEME_B: SpringPreset = {
  damping: 16,
  stiffness: 52,
  mass: 1.2,
  overshootClamping: true,
};

/** Serene final 3D pullback. */
export const SPRING_PULLBACK: SpringPreset = {
  damping: 14,
  stiffness: 46,
  mass: 1.1,
  overshootClamping: true,
};

/** Fast, crisp exits (always faster than entrances). */
export const SPRING_EXIT: SpringPreset = {
  damping: 38,
  stiffness: 320,
  mass: 1.0,
  overshootClamping: true,
};

const SPRING_CLICK_RELEASE: SpringPreset = {
  damping: 16,
  stiffness: 380,
  mass: 0.6,
  overshootClamping: false,
};

export interface SpringTiming {
  /** Frames to wait before the spring starts. */
  readonly delay?: number;
  /** Stretch or compress the spring to exactly this length. */
  readonly durationInFrames?: number;
  /**
   * How close to 1 counts as finished when `durationInFrames` is set. Lower it if the
   * remaining distance would be visible as a snap on large moves.
   */
  readonly restThreshold?: number;
}

/** A 0 to 1 spring driven by the current frame. */
export function springAt(
  frame: number,
  fps: number,
  config: SpringPreset,
  { delay = 0, durationInFrames, restThreshold }: SpringTiming = {},
): number {
  return spring({
    frame: frame - delay,
    fps,
    config,
    ...(durationInFrames === undefined ? {} : { durationInFrames }),
    ...(restThreshold === undefined ? {} : { durationRestThreshold: restThreshold }),
  });
}

// ---------------------------------------------------------------------------
// Easing and interpolation
// ---------------------------------------------------------------------------

export type EasingFunction = (t: number) => number;

export const EASE = {
  /** Entrances. */
  out: Easing.bezier(0.16, 1, 0.3, 1),
  /** Exits. */
  in: Easing.bezier(0.7, 0, 0.84, 0),
  /** Symmetric moves between two resting states. */
  inOut: Easing.bezier(0.65, 0, 0.35, 1),
  editorial: Easing.bezier(0.22, 1, 0.36, 1),
  camera: Easing.bezier(0.6, 0, 0.18, 1),
  /** Hand-like: quick departure, long settle onto the target. */
  cursor: Easing.bezier(0.42, 0, 0.16, 1),
} as const satisfies Record<string, EasingFunction>;

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function lerp(from: number, to: number, t: number): number {
  return from + (to - from) * t;
}

/** Eased, clamped interpolation between two frames. */
export function tween(
  frame: number,
  [startFrame, endFrame]: readonly [number, number],
  [from, to]: readonly [number, number],
  easing: EasingFunction = EASE.out,
): number {
  return interpolate(frame, [startFrame, endFrame], [from, to], {
    easing,
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
}

// ---------------------------------------------------------------------------
// Camera
// ---------------------------------------------------------------------------

export interface Point {
  readonly x: number;
  readonly y: number;
}

export interface Size {
  readonly width: number;
  readonly height: number;
}

/** Degrees. Keep within a few degrees; text softens as the angle grows. */
export interface CameraTilt {
  readonly rotateX: number;
  readonly rotateY: number;
  readonly rotateZ: number;
  /** Distance to the projection plane in px. Larger is flatter. */
  readonly perspective?: number;
}

export interface CameraState {
  /** Point in stage coordinates that the camera looks at. */
  readonly focus: Point;
  readonly zoom: number;
  /** Screen position where `focus` lands. Defaults to the viewport center. */
  readonly anchor?: Point;
  /**
   * Presence selects the 3D pipeline, even at zero degrees. Set it for the whole shot
   * or not at all: switching mid-shot changes how Chrome rasterizes text.
   */
  readonly tilt?: CameraTilt;
}

const DEFAULT_PERSPECTIVE = 2400;
/** Small enough that a spring segment lands without a visible jump on its last frame. */
const CAMERA_REST_THRESHOLD = 0.0002;
const DEFAULT_VIEWPORT: Size = { width: VIDEO.width, height: VIDEO.height };

function viewportCenter(viewport: Size): Point {
  return { x: viewport.width / 2, y: viewport.height / 2 };
}

/** Stable CSS numbers without snapping to whole pixels, which would stutter slow pans. */
function css(value: number): string {
  return String(Math.round(value * 10_000) / 10_000);
}

/**
 * Style for the stage element that holds the scene. `focus` maps exactly onto `anchor`,
 * and zoom and tilt pivot around it.
 *
 * `will-change` is intentionally absent: it makes Chrome scale a cached bitmap, which
 * blurs text on push-ins.
 */
export function computeCameraStyle(
  camera: CameraState,
  viewport: Size = DEFAULT_VIEWPORT,
): CSSProperties {
  const { focus, zoom, tilt, anchor = viewportCenter(viewport) } = camera;

  const transform =
    tilt === undefined
      ? [
          `translate(${css(anchor.x - focus.x * zoom)}px, ${css(anchor.y - focus.y * zoom)}px)`,
          `scale(${css(zoom)})`,
        ]
      : [
          `translate(${css(anchor.x)}px, ${css(anchor.y)}px)`,
          `perspective(${css(tilt.perspective ?? DEFAULT_PERSPECTIVE)}px)`,
          `rotateX(${css(tilt.rotateX)}deg)`,
          `rotateY(${css(tilt.rotateY)}deg)`,
          `rotateZ(${css(tilt.rotateZ)}deg)`,
          `scale(${css(zoom)})`,
          `translate(${css(-focus.x)}px, ${css(-focus.y)}px)`,
        ];

  return {
    position: "absolute",
    left: 0,
    top: 0,
    transformOrigin: "0 0",
    transform: transform.join(" "),
  };
}

export type Transition =
  | { readonly kind: "ease"; readonly easing: EasingFunction }
  | { readonly kind: "spring"; readonly config: SpringPreset };

export interface CameraKeyframe extends CameraState {
  readonly frame: number;
  /** How the camera arrives here from the previous keyframe. */
  readonly transition?: Transition;
}

const DEFAULT_CAMERA_TRANSITION: Transition = { kind: "ease", easing: EASE.camera };
const LEVEL_TILT: CameraTilt = { rotateX: 0, rotateY: 0, rotateZ: 0 };

/**
 * Camera state at `frame`. Keyframes must be in ascending frame order; repeat a state at
 * two frames to hold it. Zoom is interpolated geometrically so its speed reads as constant.
 */
export function interpolateCamera(
  frame: number,
  fps: number,
  keyframes: readonly [CameraKeyframe, ...CameraKeyframe[]],
  viewport: Size = DEFAULT_VIEWPORT,
): CameraState {
  let from: CameraKeyframe = keyframes[0];
  let to: CameraKeyframe = keyframes[0];
  for (const keyframe of keyframes) {
    if (keyframe.frame < to.frame) {
      throw new Error("Camera keyframes must be in ascending frame order");
    }
    from = to;
    to = keyframe;
    if (keyframe.frame > frame) break;
  }

  const span = to.frame - from.frame;
  let t: number;
  if (frame >= to.frame) {
    t = 1;
  } else if (frame <= from.frame || span === 0) {
    t = 0;
  } else {
    const transition = to.transition ?? DEFAULT_CAMERA_TRANSITION;
    t =
      transition.kind === "ease"
        ? transition.easing((frame - from.frame) / span)
        : springAt(frame - from.frame, fps, transition.config, {
            durationInFrames: span,
            restThreshold: CAMERA_REST_THRESHOLD,
          });
  }

  const mix = (a: number, b: number) => lerp(a, b, t);
  const mixPoint = (a: Point, b: Point): Point => ({ x: mix(a.x, b.x), y: mix(a.y, b.y) });

  const usesAnchor = keyframes.some((k) => k.anchor !== undefined);
  const usesTilt = keyframes.some((k) => k.tilt !== undefined);
  const center = viewportCenter(viewport);
  const fromTilt = from.tilt ?? LEVEL_TILT;
  const toTilt = to.tilt ?? LEVEL_TILT;

  return {
    focus: mixPoint(from.focus, to.focus),
    zoom: from.zoom * (to.zoom / from.zoom) ** t,
    ...(usesAnchor ? { anchor: mixPoint(from.anchor ?? center, to.anchor ?? center) } : {}),
    ...(usesTilt
      ? {
          tilt: {
            rotateX: mix(fromTilt.rotateX, toTilt.rotateX),
            rotateY: mix(fromTilt.rotateY, toTilt.rotateY),
            rotateZ: mix(fromTilt.rotateZ, toTilt.rotateZ),
            perspective: mix(
              fromTilt.perspective ?? DEFAULT_PERSPECTIVE,
              toTilt.perspective ?? DEFAULT_PERSPECTIVE,
            ),
          },
        }
      : {}),
  };
}

// ---------------------------------------------------------------------------
// Cursor
// ---------------------------------------------------------------------------

export type CursorAction =
  | {
      readonly kind: "move";
      readonly startFrame: number;
      readonly durationInFrames: number;
      readonly to: Point;
      /** Sideways bow as a fraction of travel distance. Negative bows the other way. */
      readonly arc?: number;
    }
  | { readonly kind: "click"; readonly frame: number }
  /** Button held down. Overlap with a `move` to drag or swipe. */
  | { readonly kind: "hold"; readonly startFrame: number; readonly durationInFrames: number };

export interface CursorScript {
  readonly start: Point;
  readonly actions: readonly CursorAction[];
}

export interface CursorRipple {
  /** Where the button went down; the ripple stays there if the cursor moves on. */
  readonly at: Point;
  /** 0 to 1. */
  readonly progress: number;
}

export interface CursorState {
  readonly position: Point;
  /** 1 at rest, below 1 while pressed, slightly above 1 on release. */
  readonly scale: number;
  readonly pressed: boolean;
  readonly ripples: readonly CursorRipple[];
}

type MoveAction = Extract<CursorAction, { kind: "move" }>;

interface Press {
  readonly down: number;
  readonly up: number;
}

const DEFAULT_ARC = 0.12;
const PRESS_DEPTH = 0.16;
const PRESS_LEAD_SECONDS = 0.07;
const RIPPLE_SECONDS = 0.5;

function quadraticArc(from: Point, to: Point, arc: number, t: number): Point {
  // Control point offset along the normal of the straight path.
  const control: Point = {
    x: (from.x + to.x) / 2 - (to.y - from.y) * arc,
    y: (from.y + to.y) / 2 + (to.x - from.x) * arc,
  };
  const u = 1 - t;
  return {
    x: u * u * from.x + 2 * u * t * control.x + t * t * to.x,
    y: u * u * from.y + 2 * u * t * control.y + t * t * to.y,
  };
}

function positionAt(frame: number, start: Point, moves: readonly MoveAction[]): Point {
  let position = start;
  for (const move of moves) {
    if (frame <= move.startFrame) break;
    const progress = (frame - move.startFrame) / move.durationInFrames;
    if (progress < 1) {
      return quadraticArc(position, move.to, move.arc ?? DEFAULT_ARC, EASE.cursor(progress));
    }
    position = move.to;
  }
  return position;
}

function toPress(action: CursorAction): readonly Press[] {
  switch (action.kind) {
    case "move":
      return [];
    case "click":
      return [{ down: action.frame, up: action.frame }];
    case "hold":
      return [{ down: action.startFrame, up: action.startFrame + action.durationInFrames }];
  }
}

/** Cursor position, press spring and click ripples at `frame`. */
export function interpolateCursor(frame: number, fps: number, script: CursorScript): CursorState {
  const moves = script.actions
    .filter((action): action is MoveAction => action.kind === "move")
    .sort((a, b) => a.startFrame - b.startFrame);

  let previousEnd = Number.NEGATIVE_INFINITY;
  for (const move of moves) {
    if (move.durationInFrames <= 0) {
      throw new Error("Cursor moves need a positive duration");
    }
    if (move.startFrame < previousEnd) {
      throw new Error(`Cursor move at frame ${move.startFrame} overlaps the previous move`);
    }
    previousEnd = move.startFrame + move.durationInFrames;
  }

  const presses = script.actions.flatMap(toPress).sort((a, b) => a.down - b.down);
  const lead = Math.max(1, Math.round(PRESS_LEAD_SECONDS * fps));
  const rippleFrames = Math.max(1, Math.round(RIPPLE_SECONDS * fps));

  // The most recently begun press owns the scale.
  const current = presses.findLast((press) => frame > press.down - lead);
  let amount = 0;
  if (current !== undefined) {
    if (frame < current.down) {
      amount = EASE.inOut((frame - (current.down - lead)) / lead);
    } else if (frame <= current.up) {
      amount = 1;
    } else {
      amount = 1 - springAt(frame - current.up, fps, SPRING_CLICK_RELEASE);
    }
  }

  return {
    position: positionAt(frame, script.start, moves),
    scale: 1 - PRESS_DEPTH * amount,
    pressed: current !== undefined && frame >= current.down && frame <= current.up,
    ripples: presses
      .filter((press) => frame >= press.down && frame < press.down + rippleFrames)
      .map((press) => ({
        at: positionAt(press.down, script.start, moves),
        progress: (frame - press.down) / rippleFrames,
      })),
  };
}
