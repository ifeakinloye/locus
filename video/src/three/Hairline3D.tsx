import type { FC } from "react";

import { poseTransform } from "../lib/motion";

export interface Vec3 {
  readonly x: number;
  readonly y: number;
  readonly z: number;
}

/**
 * True 3D hairline segment connecting `from` -> `to` in the current `preserve-3d` space.
 * Supports partial draw progress (`0..1`) cleanly with zero shimmer.
 */
export const Hairline3D: FC<{
  readonly from: Vec3;
  readonly to: Vec3;
  readonly thickness?: number;
  readonly color?: string;
  readonly progress?: number;
  readonly dashed?: boolean;
  readonly opacity?: number;
}> = ({
  from,
  to,
  thickness = 3,
  color = "rgba(10, 10, 11, 0.28)",
  progress = 1,
  dashed = false,
  opacity = 1,
}) => {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const dz = to.z - from.z;
  const fullLen = Math.hypot(dx, dy, dz);
  const len = fullLen * Math.max(0, Math.min(1, progress));
  if (len <= 0.1 || opacity <= 0.001) return null;

  const yaw = (Math.atan2(dy, dx) * 180) / Math.PI;
  const pitch = (-Math.atan2(dz, Math.hypot(dx, dy)) * 180) / Math.PI;

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: len,
        height: thickness,
        transformOrigin: "0 50%",
        // Apply Z rotation then Y pitch around origin (0, 50%)
        transform: `translate3d(${from.x.toFixed(4)}px, ${(from.y - thickness / 2).toFixed(4)}px, ${from.z.toFixed(4)}px) rotateZ(${yaw.toFixed(4)}deg) rotateY(${pitch.toFixed(4)}deg)`,
        opacity,
        background: dashed ? "none" : color,
        borderTop: dashed ? `${thickness}px dashed ${color}` : undefined,
        boxSizing: "border-box",
        pointerEvents: "none",
      }}
    />
  );
};

// Keep poseTransform imported for potential static callers
export { poseTransform };
