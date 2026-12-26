import type { CSSProperties, FC, ReactNode } from "react";

import { APP_THEME, FONTS, RADII, SHADOWS, type Appearance } from "../lib/tokens";

export type WindowChrome =
  /** A separate title bar above the content. */
  | { readonly kind: "titlebar"; readonly title?: string }
  /** Traffic lights float over the content, as in apps with a hidden title bar. */
  | { readonly kind: "overlay" }
  /** No traffic lights. */
  | { readonly kind: "none" };

export interface DeviceFrameProps {
  /** Outer window size in px, title bar included. */
  readonly width: number;
  readonly height: number;
  readonly appearance?: Appearance;
  readonly chrome?: WindowChrome;
  /** Scales chrome details (radius, traffic lights, title bar) with the content. */
  readonly uiScale?: number;
  readonly elevation?: "flat" | "resting" | "floating";
  /** Strength of the ambient glass reflection, 0 to 1. */
  readonly reflection?: number;
  readonly children?: ReactNode;
  readonly style?: CSSProperties;
}

const TITLE_BAR_HEIGHT = 38;
const TRAFFIC_LIGHTS = [
  { fill: "#FF5F57", rim: "#E0443E" },
  { fill: "#FEBC2E", rim: "#DEA123" },
  { fill: "#28C840", rim: "#1AAB29" },
] as const;

const TrafficLights: FC<{ readonly uiScale: number }> = ({ uiScale }) => (
  <div
    style={{
      position: "absolute",
      left: 13 * uiScale,
      top: ((TITLE_BAR_HEIGHT - 12) / 2) * uiScale,
      display: "flex",
      gap: 8 * uiScale,
    }}
  >
    {TRAFFIC_LIGHTS.map((light) => (
      <div
        key={light.fill}
        style={{
          width: 12 * uiScale,
          height: 12 * uiScale,
          borderRadius: "50%",
          background: light.fill,
          boxShadow: `inset 0 0 0 ${0.5 * uiScale}px ${light.rim}`,
        }}
      />
    ))}
  </div>
);

export const DeviceFrame: FC<DeviceFrameProps> = ({
  width,
  height,
  appearance = "light",
  chrome = { kind: "overlay" },
  uiScale = 1,
  elevation = "resting",
  reflection = 0,
  children,
  style,
}) => {
  const theme = APP_THEME[appearance];
  const dark = appearance === "dark";
  const radius = RADII.window * uiScale;
  const barHeight = chrome.kind === "titlebar" ? TITLE_BAR_HEIGHT * uiScale : 0;

  const outerRim = `0 0 0 1px ${dark ? "rgba(0, 0, 0, 0.70)" : "rgba(13, 16, 22, 0.12)"}`;
  const shadow =
    elevation === "flat"
      ? outerRim
      : `${outerRim}, ${elevation === "floating" ? SHADOWS.windowFloating : SHADOWS.windowResting}`;

  return (
    <div
      style={{
        position: "relative",
        width,
        height,
        borderRadius: radius,
        boxShadow: shadow,
        ...style,
      }}
    >
      <div
        style={{
          position: "absolute",
          inset: 0,
          overflow: "hidden",
          borderRadius: radius,
          background: theme.window,
          color: theme.text,
          fontFamily: FONTS.ui,
        }}
      >
        {chrome.kind === "titlebar" ? (
          <div
            style={{
              height: barHeight,
              boxSizing: "border-box",
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
              background: theme.sidebar,
              borderBottom: `1px solid ${theme.hairline}`,
              color: theme.textSecondary,
              fontSize: 13 * uiScale,
              fontWeight: 600,
            }}
          >
            {chrome.title}
          </div>
        ) : null}
        <div style={{ position: "relative", width, height: height - barHeight, overflow: "hidden" }}>
          {children}
        </div>
        {chrome.kind === "none" ? null : <TrafficLights uiScale={uiScale} />}
      </div>

      {reflection > 0 ? (
        <div
          style={{
            position: "absolute",
            inset: 0,
            borderRadius: radius,
            opacity: reflection,
            background: `linear-gradient(118deg, rgba(255, 255, 255, ${dark ? 0.09 : 0.35}) 0%, rgba(255, 255, 255, 0) 38%)`,
            pointerEvents: "none",
          }}
        />
      ) : null}

      {/* Inner rim, drawn above the content so edge-to-edge UI cannot cover it. */}
      <div
        style={{
          position: "absolute",
          inset: 0,
          borderRadius: radius,
          boxShadow: dark
            ? "inset 0 0 0 1px rgba(255, 255, 255, 0.11), inset 0 1px 0 rgba(255, 255, 255, 0.08)"
            : "inset 0 0 0 1px rgba(255, 255, 255, 0.55)",
          pointerEvents: "none",
        }}
      />
    </div>
  );
};
