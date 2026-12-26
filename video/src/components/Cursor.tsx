import type { FC } from "react";

import { ramp, smoothstep, type CursorState, type Point } from "../lib/motion";
import { COLORS } from "../lib/tokens";

// ---------------------------------------------------------------------------
// Feel: lean, hover, press. Pure functions of the frame, shared by B4 and B6.
// ---------------------------------------------------------------------------

/** Damped ring-down from 1 at `t = 0`: dips past zero once, then dies by `4 * tau`. */
export const ringDown = (t: number, tau: number, period: number): number =>
  t < 0 ? 0 : Math.exp(-t / tau) * Math.cos((2 * Math.PI * t) / period) * (1 - ramp(t, 2.5 * tau, 4 * tau));

/** 0 at `start`, overshoots once, exactly 1 from `start + 4 * tau`. For anything that pops in. */
export const popIn = (frame: number, start: number, tau = 3.4, period = 14): number =>
  frame <= start ? 0 : 1 - ringDown(frame - start, tau, period);

/** 0 to 1 press depth: accelerates down into the click frame, then rebounds past rest. */
export const pressAt = (frame: number, click: number, tau = 7, period = 14): number =>
  frame <= click
    ? ramp(frame, click - 5, click, (u) => u * u)
    : ringDown(frame - click, tau, period);

export interface HoverWindow {
  /** Hover grows from `enter` to `arrive` and lets go from `leave` to `gone`. */
  readonly enter: number;
  readonly arrive: number;
  readonly leave: number;
  readonly gone: number;
}

export const hoverAt = (frame: number, w: HoverWindow): number =>
  ramp(frame, w.enter, w.arrive) - ramp(frame, w.leave, w.gone);

export interface CursorFeelScript {
  /** Screen position of the tip. */
  readonly at: (frame: number) => Point;
  readonly hovers: readonly HoverWindow[];
  /** Click frames, and where the ring stays pinned. */
  readonly clicks: readonly { readonly frame: number; readonly at: (frame: number) => Point }[];
}

export interface CursorFeel extends CursorState {
  /** Lean in degrees about the tip. Always 0 while hovering. */
  readonly rz: number;
}

const HOVER_GROW = 0.12;
const PRESS_DEPTH = 0.2;
const PRESS_TILT = -5;
const RING_FRAMES = 20;
const MAX_LEAN = 9;

export function cursorFeel(frame: number, { at, hovers, clicks }: CursorFeelScript): CursorFeel {
  const hover = hovers.reduce((sum, w) => sum + hoverAt(frame, w), 0);
  const press = clicks.reduce((sum, c) => sum + pressAt(frame, c.frame), 0);

  // The tail trails the tip like a light pendulum: velocity over 4 frames, read 2 frames late.
  const a = at(frame - 4);
  const b = at(frame);
  const drag = (0.92 * (b.x - a.x) - 0.39 * (b.y - a.y)) / 4;
  const lean = MAX_LEAN * Math.tanh(drag / 16) * (1 - hover);

  return {
    position: b,
    scale: 1 + HOVER_GROW * hover - PRESS_DEPTH * press,
    rz: lean + PRESS_TILT * press,
    pressed: press > 0.5,
    ripples: clicks
      .filter((c) => frame >= c.frame && frame < c.frame + RING_FRAMES)
      .map((c) => ({ at: c.at(frame), progress: (frame - c.frame) / RING_FRAMES })),
  };
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

export interface CursorProps {
  /** From `cursorFeel`. Coordinates are relative to the nearest positioned parent. */
  readonly state: CursorState & { readonly rz?: number };
  /** Arrow height in px. */
  readonly size?: number;
  readonly ringColor?: string;
}

const VIEWBOX = { width: 24, height: 34 } as const;
/** The arrow tip inside the viewBox. */
const HOTSPOT = { x: 2.6, y: 2.2 } as const;
const ARROW =
  "M2.6 2.2 V26.4 L8.3 21.2 L12.1 30.2 Q12.5 31.1 13.4 30.7 L16.2 29.5 Q17.1 29.1 16.7 28.2 L12.9 19.4 H20.6 Z";

/** One crisp ring and a soft disc leaving the click point. SVG, so the edge stays subpixel. */
const ClickRing: FC<{ readonly at: Point; readonly progress: number; readonly size: number; readonly color: string }> = ({
  at,
  progress,
  size,
  color,
}) => {
  const out = 1 - (1 - progress) ** 3;
  const fade = 1 - smoothstep(progress);
  const box = size * 2.6;
  return (
    <svg
      width={box}
      height={box}
      viewBox={`${-box / 2} ${-box / 2} ${box} ${box}`}
      style={{ position: "absolute", left: at.x - box / 2, top: at.y - box / 2, display: "block" }}
    >
      <circle r={size * (0.12 + 0.5 * out)} fill={color} fillOpacity={0.26 * fade} />
      <circle
        r={size * (0.2 + 0.9 * out)}
        fill="none"
        stroke={color}
        strokeWidth={size * (0.1 - 0.075 * out)}
        strokeOpacity={0.95 * fade}
      />
    </svg>
  );
};

export const Cursor: FC<CursorProps> = ({ state, size = 56, ringColor = COLORS.blueBright }) => {
  const unit = size / VIEWBOX.height;
  // Closer to the glass while pressed: the shadow tightens under the arrow.
  const height = Math.max(0, (state.scale - 0.9) / 0.3);

  return (
    <div style={{ position: "absolute", left: 0, top: 0, pointerEvents: "none" }}>
      {state.ripples.map((ripple, index) => (
        <ClickRing key={index} at={ripple.at} progress={ripple.progress} size={size} color={ringColor} />
      ))}
      <svg
        width={VIEWBOX.width * unit}
        height={size}
        viewBox={`0 0 ${VIEWBOX.width} ${VIEWBOX.height}`}
        style={{
          position: "absolute",
          left: state.position.x - HOTSPOT.x * unit,
          top: state.position.y - HOTSPOT.y * unit,
          overflow: "visible",
          transform: `rotate(${(state.rz ?? 0).toFixed(3)}deg) scale(${state.scale.toFixed(4)})`,
          transformOrigin: `${HOTSPOT.x * unit}px ${HOTSPOT.y * unit}px`,
          filter:
            `drop-shadow(0 ${(1 + 1.5 * height).toFixed(2)}px ${(1 + height).toFixed(2)}px rgba(13, 16, 22, 0.28)) ` +
            `drop-shadow(0 ${(3 + 7 * height).toFixed(2)}px ${(4 + 6 * height).toFixed(2)}px rgba(13, 16, 22, 0.22))`,
        }}
      >
        <path d={ARROW} fill="#0B0B0C" stroke="#FFFFFF" strokeWidth={4.2} strokeLinejoin="round" paintOrder="stroke" />
        {/* Rounds the ink corners themselves, so the point reads soft rather than spiky. */}
        <path d={ARROW} fill="#0B0B0C" stroke="#0B0B0C" strokeWidth={0.9} strokeLinejoin="round" />
      </svg>
    </div>
  );
};
