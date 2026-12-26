import type { FC } from "react";

import { EASE, type CursorState } from "../lib/motion";
import { COLORS } from "../lib/tokens";

export interface CursorProps {
  /** From `interpolateCursor`. Coordinates are relative to the nearest positioned parent. */
  readonly state: CursorState;
  /** Arrow height in px. */
  readonly size?: number;
  readonly rippleColor?: string;
  readonly opacity?: number;
}

const VIEWBOX = { width: 23, height: 33 } as const;
/** The arrow tip inside the viewBox. */
const HOTSPOT = 2;

export const Cursor: FC<CursorProps> = ({
  state,
  size = 34,
  rippleColor = COLORS.blueBright,
  opacity = 1,
}) => {
  const unit = size / VIEWBOX.height;

  return (
    <div style={{ position: "absolute", left: 0, top: 0, opacity, pointerEvents: "none" }}>
      {state.ripples.map((ripple, index) => {
        const radius = size * (0.2 + 0.75 * EASE.out(ripple.progress));
        return (
          <div
            key={index}
            style={{
              position: "absolute",
              left: ripple.at.x - radius,
              top: ripple.at.y - radius,
              width: radius * 2,
              height: radius * 2,
              borderRadius: "50%",
              border: `${Math.max(1, size / 18)}px solid ${rippleColor}`,
              boxSizing: "border-box",
              opacity: 0.6 * (1 - ripple.progress) ** 2,
            }}
          />
        );
      })}
      <svg
        width={VIEWBOX.width * unit}
        height={size}
        viewBox={`0 0 ${VIEWBOX.width} ${VIEWBOX.height}`}
        style={{
          position: "absolute",
          left: state.position.x - HOTSPOT * unit,
          top: state.position.y - HOTSPOT * unit,
          overflow: "visible",
          transform: `scale(${state.scale})`,
          transformOrigin: `${HOTSPOT * unit}px ${HOTSPOT * unit}px`,
          filter: `drop-shadow(0 ${size * 0.05}px ${size * 0.07}px rgba(0, 0, 0, 0.30))`,
        }}
      >
        <path
          d="M2 2 V26.2 L7.7 20.8 L11.5 29.9 L16.2 27.9 L12.4 19.1 H20.2 Z"
          fill="#0B0B0C"
          stroke="#FFFFFF"
          strokeWidth={3}
          strokeLinejoin="round"
          paintOrder="stroke"
        />
      </svg>
    </div>
  );
};
