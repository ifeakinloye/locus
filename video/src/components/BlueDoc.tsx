import type { FC } from "react";

import type { BlueDocState } from "../lib/handoffs";
import { poseTransform } from "../lib/motion";

const CANVAS_W = 1000;
const CANVAS_H = 500;

/**
 * Single continuous SVG morph for the blue Locus document:
 * icon blue page (69×85) <-> headline highlight block (760–880×150) <-> 4-card deck back (300×392).
 *
 * Rendered as SVG `<rect>` inside a fixed 1000×500 box centered at `(cx, cy, z)` so there is
 * ZERO CSS width/height whole-pixel snapping shimmer!
 */
export const BlueDoc: FC<{
  readonly state: BlueDocState;
  readonly idPrefix?: string;
  readonly rx?: number;
  readonly ry?: number;
  readonly rz?: number;
  readonly opacity?: number;
  readonly backfaceHidden?: boolean;
  /** 0 to 1: a band of light crossing the page. Outside the page at both ends, so it never fades. */
  readonly sheen?: number;
}> = ({
  state,
  idPrefix = "bdoc",
  rx = 0,
  ry = 0,
  rz = 0,
  opacity = 1,
  backfaceHidden = false,
  sheen: sheenIn = 0,
}) => {
  const sheen = sheenIn % 1;
  const { cx, cy, z, width, height, radius, linesOpacity } = state;
  const x0 = (CANVAS_W - width) / 2;
  const y0 = (CANVAS_H - height) / 2;
  const lineH = Math.max(4, height * 0.096);
  const padX = width * 0.17;
  const line1W = width * 0.41;
  const line2W = width * 0.66;
  const line3W = width * 0.52;
  const band = 190;
  const lean = height * 0.45;
  const bandX = x0 - band - lean + (width + band + lean) * sheen;

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: CANVAS_W,
        height: CANVAS_H,
        transformOrigin: "50% 50%",
        transform: poseTransform({
          x: cx - CANVAS_W / 2,
          y: cy - CANVAS_H / 2,
          z,
          rx,
          ry,
          rz,
        }),
        opacity,
        backfaceVisibility: backfaceHidden ? "hidden" : "visible",
        WebkitBackfaceVisibility: backfaceHidden ? "hidden" : "visible",
        pointerEvents: "none",
      }}
    >
      <svg
        width={CANVAS_W}
        height={CANVAS_H}
        viewBox={`0 0 ${CANVAS_W} ${CANVAS_H}`}
        style={{ display: "block", overflow: "visible" }}
      >
        <defs>
          <linearGradient id={`${idPrefix}-fill`} x1="0%" y1="0%" x2="100%" y2="100%">
            <stop offset="0%" stopColor="#60A5FA" stopOpacity="0.98" />
            <stop offset="48%" stopColor="#3B82F6" stopOpacity="0.98" />
            <stop offset="100%" stopColor="#1D4ED8" stopOpacity="0.99" />
          </linearGradient>
          <linearGradient id={`${idPrefix}-rim`} x1="0%" y1="0%" x2="100%" y2="100%">
            <stop offset="0%" stopColor="#EFF6FF" stopOpacity="0.72" />
            <stop offset="40%" stopColor="#BFDBFE" stopOpacity="0.24" />
            <stop offset="100%" stopColor="#BFDBFE" stopOpacity="0.38" />
          </linearGradient>
          <filter id={`${idPrefix}-shadow`} x="-35%" y="-60%" width="170%" height="220%">
            <feDropShadow dx="0" dy="16" stdDeviation="20" floodColor="#0F172A" floodOpacity="0.22" />
          </filter>
          <linearGradient id={`${idPrefix}-sheen`}>
            <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0" />
            <stop offset="55%" stopColor="#FFFFFF" stopOpacity="0.34" />
            <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
          </linearGradient>
          <clipPath id={`${idPrefix}-page`}>
            <rect x={x0} y={y0} width={width} height={height} rx={radius} ry={radius} />
          </clipPath>
        </defs>

        <rect
          x={x0}
          y={y0}
          width={width}
          height={height}
          rx={radius}
          ry={radius}
          fill={`url(#${idPrefix}-fill)`}
          filter={`url(#${idPrefix}-shadow)`}
        />
        {sheen > 0 && sheen < 1 ? (
          <g clipPath={`url(#${idPrefix}-page)`}>
            {/* Skewed as a rect, so the gradient leans with it and no edge shows. */}
            <rect
              width={band}
              height={height}
              fill={`url(#${idPrefix}-sheen)`}
              transform={`translate(${bandX + lean} ${y0}) skewX(${(-Math.atan(lean / height) * 180) / Math.PI})`}
            />
          </g>
        ) : null}
        <rect
          x={x0 + 1.5}
          y={y0 + 1.5}
          width={Math.max(1, width - 3)}
          height={Math.max(1, height - 3)}
          rx={Math.max(1, radius - 1.5)}
          ry={Math.max(1, radius - 1.5)}
          fill="none"
          stroke={`url(#${idPrefix}-rim)`}
          strokeWidth="2.5"
        />

        {linesOpacity > 0.005 ? (
          <g opacity={linesOpacity}>
            <rect
              x={x0 + padX}
              y={y0 + height * 0.21}
              width={line1W}
              height={lineH}
              rx={lineH / 2}
              fill="#FFFFFF"
              fillOpacity="0.98"
            />
            <rect
              x={x0 + padX}
              y={y0 + height * 0.45}
              width={line2W}
              height={lineH}
              rx={lineH / 2}
              fill="#FFFFFF"
              fillOpacity="0.95"
            />
            <rect
              x={x0 + padX}
              y={y0 + height * 0.69}
              width={line3W}
              height={lineH}
              rx={lineH / 2}
              fill="#FFFFFF"
              fillOpacity="0.90"
            />
          </g>
        ) : null}
      </svg>
    </div>
  );
};
