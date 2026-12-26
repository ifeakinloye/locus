import type { FC, ReactNode } from "react";

/**
 * Single root 3D perspective stage for Locus v7.
 * One `perspective: 2400px` at viewport center (960, 540); every child inherits
 * `preserve-3d` so Chrome NEVER switches 2D↔3D pipelines mid-shot.
 */
export const Stage: FC<{ readonly children: ReactNode }> = ({ children }) => {
  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
        perspective: "2400px",
        perspectiveOrigin: "960px 540px",
        transformStyle: "preserve-3d",
        overflow: "visible",
      }}
    >
      <div
        style={{
          position: "absolute",
          inset: 0,
          transformStyle: "preserve-3d",
        }}
      >
        {children}
      </div>
    </div>
  );
};
