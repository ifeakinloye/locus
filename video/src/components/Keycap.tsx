import type { FC } from "react";

import { SPRING_BRACKET, clamp, springAt } from "../lib/motion";
import { COLORS, FONTS, type Appearance } from "../lib/tokens";

export interface KeycapProps {
  readonly label: string;
  /** Frames since keycap entered view. */
  readonly enterAge: number;
  /** Frames since key was pressed down (`null` when unpressed). */
  readonly pressAge?: number | null;
  readonly fps: number;
  readonly size?: number;
  /** Fill accent when pressed (blue by default, or red for Exclude). */
  readonly pressColor?: string;
  readonly appearance?: Appearance;
  readonly sublabel?: string;
}

/**
 * Tactile macOS-inspired mechanical keycap that rises on `SPRING_BRACKET`
 * and depresses crisply when struck.
 */
export const Keycap: FC<KeycapProps> = ({
  label,
  enterAge,
  pressAge = null,
  fps,
  size = 104,
  pressColor = COLORS.blue,
  appearance = "light",
  sublabel,
}) => {
  const enterP = springAt(enterAge, fps, SPRING_BRACKET);
  const enterY = (1 - enterP) * 26;
  const opacity = clamp(enterP * 1.4, 0, 1);

  let pressAmount = 0;
  if (pressAge !== null && pressAge >= 0) {
    if (pressAge < 10) {
      pressAmount = springAt(pressAge, fps, SPRING_BRACKET);
    } else {
      pressAmount = 1 - springAt(pressAge - 10, fps, SPRING_BRACKET);
    }
  }
  pressAmount = clamp(pressAmount, 0, 1);

  const isPressed = pressAmount > 0.35;
  const dark = appearance === "dark";
  const baseBg = dark ? "#1C1F26" : "#FFFFFF";
  const baseText = dark ? COLORS.bone : COLORS.ink;
  const baseRim = dark ? "rgba(255,255,255,0.16)" : "rgba(10,10,11,0.12)";
  const baseLip = dark ? "#0A0C10" : "#D9D6CE";

  const yOffset = enterY + pressAmount * 6;
  const scale = 1 - pressAmount * 0.04;
  const lipHeight = Math.max(1, Math.round(6 * (1 - pressAmount * 0.75)));

  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        gap: 8,
        opacity,
        transform: `translateY(${yOffset.toFixed(2)}px) scale(${scale.toFixed(4)})`,
      }}
    >
      <div
        style={{
          width: size,
          height: size,
          borderRadius: 20,
          background: isPressed ? pressColor : baseBg,
          color: isPressed ? COLORS.white : baseText,
          border: `1.5px solid ${isPressed ? pressColor : baseRim}`,
          boxShadow: isPressed
            ? `0 2px 10px rgba(13,16,22,0.18), 0 ${lipHeight}px 0 rgba(0,0,0,0.22)`
            : `0 ${lipHeight}px 0 ${baseLip}, 0 12px 26px rgba(13,16,22,0.14)`,
          display: "flex",
          alignItems: "center",
          justifyContent: "center",
          fontFamily: FONTS.ui,
          fontSize: Math.round(size * 0.48),
          fontWeight: 600,
          letterSpacing: "-0.02em",
          boxSizing: "border-box",
        }}
      >
        {label}
      </div>
      {sublabel ? (
        <div
          style={{
            fontFamily: FONTS.ui,
            fontSize: 24,
            fontWeight: 600,
            color: isPressed ? pressColor : dark ? COLORS.boneSoft : COLORS.inkSoft,
          }}
        >
          {sublabel}
        </div>
      ) : null}
    </div>
  );
};
