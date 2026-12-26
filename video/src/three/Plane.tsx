import type { CSSProperties, FC, ReactNode } from "react";
import { Img, staticFile } from "remotion";

import { poseTransform, type Pose } from "../lib/motion";
import { PLATE_SIZE, type Box } from "../lib/plates";

export interface PlaneProps {
  /** Native plate path relative to `public/` (optional if rendering custom children only). */
  readonly plateSrc?: string;
  /** Region in native plate pixels (2880×1800) to crop. */
  readonly crop?: Box;
  /** Rendered width/height of the plane before pose scaling (defaults to crop dimensions). */
  readonly width?: number;
  readonly height?: number;
  readonly pose: Pose;
  readonly transformOrigin?: string;
  readonly clipPath?: string;
  readonly borderRadius?: number | string;
  readonly backfaceHidden?: boolean;
  readonly opacity?: number;
  readonly background?: string;
  readonly boxShadow?: string;
  readonly border?: string;
  readonly children?: ReactNode;
  readonly style?: CSSProperties;
}

/**
 * Leaf 3D plane using `poseTransform` (fixed 6-function GPU transform pipeline).
 * Opacity, clip-path, and overflow stay strictly on this leaf so parent `preserve-3d`
 * never flattens.
 */
export const Plane: FC<PlaneProps> = ({
  plateSrc,
  crop,
  width,
  height,
  pose,
  transformOrigin = "0 0",
  clipPath,
  borderRadius,
  backfaceHidden = false,
  opacity = 1,
  background,
  boxShadow,
  border,
  children,
  style,
}) => {
  const w = width ?? crop?.width ?? PLATE_SIZE.width;
  const h = height ?? crop?.height ?? PLATE_SIZE.height;
  const scaleX = crop ? w / crop.width : 1;
  const scaleY = crop ? h / crop.height : 1;

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: w,
        height: h,
        transformOrigin,
        transform: poseTransform(pose),
        backfaceVisibility: backfaceHidden ? "hidden" : "visible",
        WebkitBackfaceVisibility: backfaceHidden ? "hidden" : "visible",
        clipPath,
        borderRadius,
        overflow: "hidden",
        opacity,
        background,
        boxShadow,
        border,
        boxSizing: "border-box",
        ...style,
      }}
    >
      {plateSrc ? (
        <Img
          src={staticFile(plateSrc)}
          style={{
            position: "absolute",
            left: crop ? -crop.x * scaleX : 0,
            top: crop ? -crop.y * scaleY : 0,
            width: PLATE_SIZE.width * scaleX,
            height: PLATE_SIZE.height * scaleY,
            maxWidth: "none",
            display: "block",
          }}
        />
      ) : null}
      {children}
    </div>
  );
};
