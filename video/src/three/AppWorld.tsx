import type { FC, ReactNode } from "react";

import type { AppCameraState } from "../lib/handoffs";
import { poseTransform } from "../lib/motion";

/**
 * Five-track 3D App World camera (`X, Z, TOP, rx, ry`) pivoting around world (1440, 900).
 * Formula:
 *   translate3d(960 + (1440 - X)*Z, TOP + 900*Z, 0) rotateX(rx) rotateY(ry) rotateZ(0) scale3d(Z,Z,Z)
 *   child: translate3d(-1440px, -900px, 0)
 *
 * Uses `preserve-3d` throughout with zero opacity/overflow/clip on the 3D wrapper.
 */
export const AppWorld: FC<{
  readonly camera: AppCameraState;
  readonly children: ReactNode;
}> = ({ camera, children }) => {
  const tx = 960 + (1440 - camera.x) * camera.z;
  const ty = camera.top + 900 * camera.z;

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: 0,
        height: 0,
        transformStyle: "preserve-3d",
        transformOrigin: "0 0",
        transform: poseTransform({
          x: tx,
          y: ty,
          z: 0,
          rx: camera.rx,
          ry: camera.ry,
          rz: 0,
          scale: camera.z,
        }),
      }}
    >
      <div
        style={{
          position: "absolute",
          left: 0,
          top: 0,
          width: 2880,
          height: 1800,
          transformStyle: "preserve-3d",
          transformOrigin: "0 0",
          transform: "translate3d(-1440px, -900px, 0px)",
        }}
      >
        {children}
      </div>
    </div>
  );
};
