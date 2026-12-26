import type { CSSProperties, FC, ReactNode } from "react";
import { Img, staticFile } from "remotion";

import { computeCameraStyle, type CameraState } from "../lib/motion";
import { LAYOUT, type Appearance } from "../lib/tokens";
import { DeviceFrame } from "./DeviceFrame";

export interface PlateStageProps {
  readonly plateSrc: string;
  readonly camera: CameraState;
  readonly appearance?: Appearance;
  /** Aperture bounds; defaults to Lattice fixed aperture (520, 122, 1336x836). */
  readonly bounds?: {
    readonly x: number;
    readonly y: number;
    readonly width: number;
    readonly height: number;
  };
  readonly fullBleed?: boolean;
  readonly showTrafficLights?: boolean;
  readonly elevation?: "flat" | "resting" | "floating";
  readonly reflection?: number;
  readonly opacity?: number;
  readonly blurPx?: number;
  /** Children rendered directly in 2880x1800 plate coordinates (moves 1:1 with the camera!). */
  readonly plateOverlay?: ReactNode;
  /** Children rendered inside the clipped aperture frame in frame-local coordinates. */
  readonly frameOverlay?: ReactNode;
  readonly frameStyle?: CSSProperties;
}

const APERTURE_BOUNDS = {
  x: LAYOUT.apertureX,
  y: LAYOUT.apertureY,
  width: LAYOUT.apertureWidth,
  height: LAYOUT.apertureHeight,
} as const;

/**
 * Renders a 2880x1800 2x Metal Retina Locus plate inside either the fixed Lattice
 * aperture (`DeviceFrame`) or full-bleed 1920x1080 stage, driven by `CameraState`.
 */
export const PlateStage: FC<PlateStageProps> = ({
  plateSrc,
  camera,
  appearance = "light",
  bounds = APERTURE_BOUNDS,
  fullBleed = false,
  showTrafficLights = false,
  elevation = "resting",
  reflection = 0,
  opacity = 1,
  blurPx = 0,
  plateOverlay,
  frameOverlay,
  frameStyle,
}) => {
  const viewport = fullBleed
    ? { width: 1920, height: 1080 }
    : { width: bounds.width, height: bounds.height };

  const localCamera: CameraState = fullBleed
    ? camera
    : {
        ...camera,
        anchor: camera.anchor
          ? { x: camera.anchor.x - bounds.x, y: camera.anchor.y - bounds.y }
          : { x: bounds.width / 2, y: bounds.height / 2 },
      };

  const camStyle = computeCameraStyle(localCamera, viewport);
  const content = (
    <>
      <div
        style={{
          ...camStyle,
          width: LAYOUT.plateWidth,
          height: LAYOUT.plateHeight,
          filter: blurPx > 0.1 ? `blur(${blurPx.toFixed(2)}px)` : undefined,
        }}
      >
        <Img
          src={staticFile(plateSrc)}
          style={{
            display: "block",
            width: LAYOUT.plateWidth,
            height: LAYOUT.plateHeight,
          }}
        />
        {plateOverlay}
      </div>
      {frameOverlay}
    </>
  );

  if (fullBleed) {
    return (
      <div
        style={{
          position: "absolute",
          inset: 0,
          overflow: "hidden",
          opacity,
          ...frameStyle,
        }}
      >
        {content}
      </div>
    );
  }

  return (
    <div
      style={{
        position: "absolute",
        left: bounds.x,
        top: bounds.y,
        width: bounds.width,
        height: bounds.height,
        opacity,
        ...frameStyle,
      }}
    >
      <DeviceFrame
        width={bounds.width}
        height={bounds.height}
        appearance={appearance}
        chrome={showTrafficLights ? { kind: "overlay" } : { kind: "none" }}
        uiScale={bounds.width / 1440}
        elevation={elevation}
        reflection={reflection}
      >
        {content}
      </DeviceFrame>
    </div>
  );
};

/**
 * Un-highlight wipe helper (from STYLE_DECONSTRUCTION / STORYBOARD S05 & S09).
 * Covers an already-highlighted rectangle in a real capture with a desaturated/brightened
 * copy that reads as clean black-on-white paper, then reveals the genuine colored highlight
 * left-to-right via clipPath as `progress` goes 0 -> 1.
 */
export const UnhighlightReveal: FC<{
  readonly plateSrc: string;
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  /** 0 = hidden (appears unhighlighted), 1 = fully revealed real highlight. */
  readonly progress: number;
  readonly brightness?: number;
}> = ({ plateSrc, x, y, width, height, progress, brightness = 1.15 }) => {
  const revealed = Math.max(0, Math.min(1, progress));
  if (revealed >= 0.998) return null;

  const coverLeftPct = revealed * 100;
  return (
    <div
      style={{
        position: "absolute",
        left: x,
        top: y,
        width,
        height,
        overflow: "hidden",
        clipPath: `inset(0 0 0 ${coverLeftPct.toFixed(2)}%)`,
        pointerEvents: "none",
      }}
    >
      <Img
        src={staticFile(plateSrc)}
        style={{
          position: "absolute",
          left: -x,
          top: -y,
          width: LAYOUT.plateWidth,
          height: LAYOUT.plateHeight,
          filter: `grayscale(1) contrast(1.06) brightness(${brightness})`,
        }}
      />
    </div>
  );
};
