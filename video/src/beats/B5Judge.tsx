import type { CSSProperties, FC } from "react";
import { useVideoConfig } from "remotion";

import { HERO_PAGE_SHADOW } from "../components/PaperCard";
import { PANEL_CENTER, TwoAiCards, twoAiPoseAt } from "../components/TwoAiCards";
import { appCameraAt } from "../lib/handoffs";
import {
  SPRING_BRACKET,
  glide,
  lerp,
  poseTransform,
  ramp,
  settle,
  type Pose,
} from "../lib/motion";
import { PAGE_STRIP_TILES, PLATE_FILES, REGIONS, type Box } from "../lib/plates";
import { APP_THEME, COLORS, FONTS } from "../lib/tokens";
import { AppWorld } from "../three/AppWorld";
import { Page2Sheet } from "../three/PageStrip";
import { Plane } from "../three/Plane";

/** Screen rect of the loose sheet once the pullback lands: `appCameraAt(1764)` on page 2. */
const LOOSE = { x: 601.6, y: 90, scale: 0.56 } as const;
/** Mendez once it has moved left. */
const MENDEZ_REST = { x: 190, y: 226, scale: 0.5 } as const;

const PANEL_CROP: Box = { x: 2138, y: 96, width: 742, height: 430 };
const PANEL = { width: PANEL_CROP.width * 1.15, height: PANEL_CROP.height * 1.15, radius: 28 } as const;
/** Gap between the page's right edge (the hinge) and the open panel. */
const PANEL_GAP = 886 - (MENDEZ_REST.x + 1280 * MENDEZ_REST.scale);

/** Matches `Stage`. */
const PERSPECTIVE = 2400;

const PANEL_SHADOW = "0 24px 60px rgba(13, 16, 22, 0.14), 0 3px 10px rgba(13, 16, 22, 0.08)";

const groupStyle = (pose: Pose): CSSProperties => ({
  position: "absolute",
  left: 0,
  top: 0,
  width: 0,
  height: 0,
  transformStyle: "preserve-3d",
  transformOrigin: "0 0",
  transform: poseTransform(pose),
});

// ---------------------------------------------------------------------------
// Page 2 of Lindholm: B4's own sheet in B4's camera, hinged on its left edge
// ---------------------------------------------------------------------------

const TurningPage: FC<{ readonly frame: number }> = ({ frame }) => {
  const { page2Top } = PAGE_STRIP_TILES;
  const turn = ramp(frame, 1752, 1812);
  const slide = -700 * ramp(frame, 1782, 1812);
  // World units, scaled by the camera zoom: 4 is about z 2 on screen. At f1716 the pose is
  // exactly Page2Sheet's own, so the join with B4 holds.
  const pose: Pose = {
    x: page2Top.x + slide / LOOSE.scale,
    y: page2Top.y,
    z: 0.02 + 4 * ramp(frame, 1716, 1752),
    ry: -165 * turn,
  };

  return (
    <AppWorld camera={appCameraAt(frame)}>
      <Page2Sheet pose={pose} backfaceHidden />
      {/* Plain white back, visible only past edge-on. */}
      <div style={groupStyle(pose)}>
        <Plane
          width={page2Top.width}
          height={page2Top.height}
          pose={{ x: 0, y: 0, z: 0.5, ry: 180 }}
          transformOrigin="50% 50%"
          borderRadius={HERO_PAGE_SHADOW.borderRadius}
          boxShadow={HERO_PAGE_SHADOW.boxShadow}
          opacity={HERO_PAGE_SHADOW.opacity}
          backfaceHidden
        />
        <Plane
          width={page2Top.width}
          height={page2Top.height}
          pose={{ x: 0, y: 0, z: -0.5, ry: 180 }}
          transformOrigin="50% 50%"
          borderRadius={HERO_PAGE_SHADOW.borderRadius}
          background={COLORS.white}
          backfaceHidden
        />
      </div>
    </AppWorld>
  );
};

// ---------------------------------------------------------------------------
// Mendez page and its evidence panel
// ---------------------------------------------------------------------------

interface MendezState {
  readonly x: number;
  readonly y: number;
  readonly scale: number;
}

function mendezAt(frame: number): MendezState {
  const move = ramp(frame, 1776, 1830, glide);
  // Height settles first, so the page is clear of the headline as its words arrive.
  const sink = ramp(frame, 1776, 1822, glide);
  return {
    x: lerp(LOOSE.x, MENDEZ_REST.x, move),
    y: lerp(LOOSE.y, MENDEZ_REST.y, sink),
    scale: lerp(LOOSE.scale, MENDEZ_REST.scale, move),
  };
}

/**
 * The pile sits well behind the turning sheet: that sheet's shadow reaches behind its own
 * plane once it rotates, and Chrome drops tiles where two planes then cross.
 */
const PILE_Z = -160;

/** A pose at depth `z` that projects onto the same screen rect as (x, y, scale) at z 0. */
function atDepth(x: number, y: number, scale: number, z: number): Pose {
  const k = (PERSPECTIVE - z) / PERSPECTIVE;
  return { x: 960 + (x - 960) * k, y: 540 + (y - 540) * k, z, scale: scale * k };
}

/** Keycaps and page leave together, fully below the frame by f1990. */
const dropAt = (frame: number): number => 960 * ramp(frame, 1950, 1990);

const MendezPage: FC<{ readonly frame: number }> = ({ frame }) => {
  const page = mendezAt(frame);
  const y = page.y + dropAt(frame);
  // Swaps on the key press; only the decision pill and the evidence highlights differ.
  const revealed = frame >= 1872;

  return (
    <>
      {/* Own plane so the shadow can grow in while the sheet above still covers the page. */}
      <Plane
        width={REGIONS.page1.width}
        height={REGIONS.page1.height}
        pose={atDepth(page.x, y, page.scale, PILE_Z - 1)}
        borderRadius={HERO_PAGE_SHADOW.borderRadius}
        boxShadow={HERO_PAGE_SHADOW.boxShadow}
        opacity={HERO_PAGE_SHADOW.opacity * ramp(frame, 1752, 1776)}
      />
      <Plane
        key={revealed ? "p17" : "p16"}
        plateSrc={revealed ? PLATE_FILES.p17 : PLATE_FILES.p16}
        crop={REGIONS.page1}
        pose={atDepth(page.x, y, page.scale, PILE_Z)}
        borderRadius={HERO_PAGE_SHADOW.borderRadius}
      />
    </>
  );
};

const centered = (z: number, rx = 0): Pose => ({
  x: -PANEL.width / 2,
  y: -PANEL.height / 2,
  z,
  rx,
});

/**
 * The evidence panel: swings out from behind the page, loses its blinded cover, then turns
 * over. Its back is `TwoAiCards`, turned by the same angle minus 180°.
 */
const EvidencePanel: FC<{ readonly frame: number }> = ({ frame }) => {
  const open = ramp(frame, 1776, 1830);
  const page = mendezAt(frame);
  const hingeX = page.x + 1280 * page.scale;
  const back = twoAiPoseAt(frame);
  const turning = frame >= 1950;
  const centerX = turning ? back.centerX : hingeX + PANEL_GAP + PANEL.width / 2;
  const centerY = turning ? back.centerY : PANEL_CENTER.y;
  const z = turning ? back.z : PANEL_CENTER.z * open;
  const shade = 96 * ramp(frame, 1874, 1912);

  return (
    <div style={groupStyle({ x: hingeX, y: 0, ry: 180 * (1 - open) })}>
      <div style={groupStyle({ x: centerX - hingeX, y: centerY, z, ry: back.turn + 180 })}>
        <Plane
          width={PANEL.width}
          height={PANEL.height}
          pose={centered(-1)}
          borderRadius={PANEL.radius}
          boxShadow={PANEL_SHADOW}
          backfaceHidden
        />
        {/* Mounted while the blinded cover still hides it completely. */}
        {frame >= 1860 ? (
          <Plane
            plateSrc={PLATE_FILES.p17}
            crop={PANEL_CROP}
            width={PANEL.width}
            height={PANEL.height}
            pose={centered(0)}
            borderRadius={PANEL.radius}
            border={`1px solid ${APP_THEME.light.hairline}`}
            backfaceHidden
          />
        ) : null}
        {/* Unmounted past edge-on (rx 96), where its back is culled. */}
        {frame < 1912 ? (
          <Plane
            plateSrc={PLATE_FILES.p16}
            crop={PANEL_CROP}
            width={PANEL.width}
            height={PANEL.height}
            pose={centered(1, shade)}
            transformOrigin="50% 0%"
            borderRadius={PANEL.radius}
            border={`1px solid ${APP_THEME.light.hairline}`}
            backfaceHidden
          />
        ) : null}
      </div>
    </div>
  );
};

// ---------------------------------------------------------------------------
// I / U / E keys
// ---------------------------------------------------------------------------

const KEYS = [
  { key: "I", label: "Include", x: 960 },
  { key: "U", label: "Unsure", x: 1210 },
  { key: "E", label: "Exclude", x: 1460 },
] as const;

const CAP = 84;
const KEY_Y = 850;

const DecisionKeys: FC<{ readonly frame: number }> = ({ frame }) => {
  const { fps } = useVideoConfig();
  const down = settle(frame - 1872, fps, SPRING_BRACKET, 10);
  const release = settle(frame - 1886, fps, SPRING_BRACKET, 16);
  const press = down * (1 - release);

  return (
    <>
      {KEYS.map((entry, index) => {
        const enter = ramp(frame, 1800 + index * 4, 1826 + index * 4, glide);
        // Starts below the frame.
        const y = KEY_Y + 330 * (1 - enter) + dropAt(frame);
        const chosen = entry.key === "U" && frame >= 1872;
        const travel = entry.key === "U" ? press : 0;

        return (
          <div
            key={entry.key}
            style={{
              position: "absolute",
              left: 0,
              top: 0,
              display: "flex",
              alignItems: "center",
              gap: 16,
              transform: poseTransform({ x: entry.x, y }),
            }}
          >
            <div
              style={{
                width: CAP,
                height: CAP,
                borderRadius: 18,
                boxSizing: "border-box",
                display: "flex",
                alignItems: "center",
                justifyContent: "center",
                background: chosen ? COLORS.blue : COLORS.white,
                color: chosen ? COLORS.white : COLORS.ink,
                border: `1.5px solid ${chosen ? COLORS.blue : "rgba(10, 10, 11, 0.12)"}`,
                boxShadow: `0 ${6 - 4.5 * travel}px 0 ${chosen ? COLORS.blueDeep : "#D9D6CE"}, 0 12px 26px rgba(13, 16, 22, 0.14)`,
                fontFamily: FONTS.ui,
                fontSize: 40,
                fontWeight: 600,
                transformOrigin: "50% 50%",
                transform: poseTransform({ x: 0, y: 6 * travel, scale: 1 - 0.04 * travel }),
              }}
            >
              {entry.key}
            </div>
            <div
              style={{
                fontFamily: FONTS.ui,
                fontSize: 30,
                fontWeight: 600,
                color: chosen ? COLORS.blue : COLORS.inkSoft,
              }}
            >
              {entry.label}
            </div>
          </div>
        );
      })}
    </>
  );
};

/** B5 · Judge for yourself · f1716..2112 (and f2112 itself, for the join with B6). */
export const B5Judge: FC<{ readonly frame: number }> = ({ frame }) => (
  <>
    {/* Under the Lindholm sheet until it turns. */}
    {frame < 1990 ? <MendezPage frame={frame} /> : null}
    {/* Gone once it has left the frame to the left. */}
    {frame < 1812 ? <TurningPage frame={frame} /> : null}
    {/* Mounts edge-on and turned away; its back faces the viewer after f1998. */}
    {frame >= 1776 && frame < 1998 ? <EvidencePanel frame={frame} /> : null}
    {/* Mounts facing away. */}
    {frame >= 1950 ? <TwoAiCards pose={twoAiPoseAt(frame)} /> : null}
    {frame >= 1800 && frame < 1990 ? <DecisionKeys frame={frame} /> : null}
  </>
);
