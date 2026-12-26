import type { CSSProperties, FC } from "react";
import { useVideoConfig } from "remotion";

import { HERO_PAGE_SHADOW } from "../components/PaperCard";
import {
  TWO_AI_CARD,
  TWO_AI_SHADOW,
  TwoAiCardFace,
  TwoAiCards,
  twoAiPoseAt,
} from "../components/TwoAiCards";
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
/** Open panel: top left of the drawer at rest. */
const PANEL_REST = { x: 886, y: 250, z: 60 } as const;

/** Matches `Stage`. */
const PERSPECTIVE = 2400;

/** Keycaps and page leave together, then the panel peels into two at `STACKED`. */
const EXIT = { start: 1950, end: 1996 } as const;
const STACKED = 1996;

const exitAt = (frame: number): number => ramp(frame, EXIT.start, EXIT.end, glide);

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
// Page 2 of Lindholm: B4's own sheet in B4's camera, filed away down and to the left
// ---------------------------------------------------------------------------

/** Screen px; far enough that the sheet and its shadow are fully off the frame. */
const FILE_AWAY = { x: -1600, y: 90, z: -240, ry: 14, rz: -7 } as const;

const FiledPage: FC<{ readonly frame: number }> = ({ frame }) => {
  const { page2Top } = PAGE_STRIP_TILES;
  const u = ramp(frame, 1752, 1812, glide);
  // World units, scaled by the camera zoom. At f1716 the pose is exactly Page2Sheet's
  // own (the pivot does not matter at rest), so the join with B4 holds.
  const pose: Pose = {
    x: page2Top.x + (FILE_AWAY.x * u) / LOOSE.scale,
    y: page2Top.y + (FILE_AWAY.y * u) / LOOSE.scale,
    z: 0.02 + (FILE_AWAY.z * u) / LOOSE.scale,
    ry: FILE_AWAY.ry * u,
    rz: FILE_AWAY.rz * u,
  };

  return (
    <AppWorld camera={appCameraAt(frame)}>
      <Page2Sheet pose={pose} transformOrigin="50% 50%" backfaceHidden />
    </AppWorld>
  );
};

// ---------------------------------------------------------------------------
// Mendez page: comes forward from under the filed sheet
// ---------------------------------------------------------------------------

/** Center-pivot pose of the Mendez page on the stage. */
function mendezAt(frame: number): Required<Pick<Pose, "x" | "y" | "z" | "rz" | "scale">> {
  const forward = ramp(frame, 1760, 1826, glide);
  const slide = ramp(frame, 1774, 1828, glide);
  // Height settles first, so the page is clear of the headline as its words arrive.
  const sink = ramp(frame, 1768, 1820, glide);
  const exit = exitAt(frame);
  const scale = lerp(LOOSE.scale, MENDEZ_REST.scale, slide) * lerp(0.9, 1, forward);
  const { width, height } = REGIONS.page1;
  const centerX = lerp(
    LOOSE.x + (width * LOOSE.scale) / 2,
    MENDEZ_REST.x + (width * MENDEZ_REST.scale) / 2,
    slide,
  );
  const centerY = lerp(
    LOOSE.y + (height * LOOSE.scale) / 2,
    MENDEZ_REST.y + (height * MENDEZ_REST.scale) / 2,
    sink,
  );

  return {
    x: centerX - width / 2 - 1060 * exit,
    y: centerY - height / 2 + 60 * (1 - forward) + 140 * exit,
    z: -280 * (1 - forward) - 160 * exit,
    rz: -4 * exit,
    scale,
  };
}

/** Where the Mendez page's right edge lands on screen: the mouth of the evidence drawer. */
function mendezRightEdge(frame: number): number {
  const page = mendezAt(frame);
  const right = page.x + (REGIONS.page1.width / 2) * (1 + page.scale);
  return 960 + ((right - 960) * PERSPECTIVE) / (PERSPECTIVE - page.z);
}

const MendezPage: FC<{ readonly frame: number }> = ({ frame }) => {
  const page = mendezAt(frame);
  // Swaps on the key press; only the decision pill and the evidence highlights differ.
  const revealed = frame >= 1872;

  return (
    <>
      {/* Own plane so the shadow can grow in while the sheet above still covers the page. */}
      <Plane
        width={REGIONS.page1.width}
        height={REGIONS.page1.height}
        pose={{ ...page, z: page.z - 1 }}
        transformOrigin="50% 50%"
        borderRadius={HERO_PAGE_SHADOW.borderRadius}
        boxShadow={HERO_PAGE_SHADOW.boxShadow}
        opacity={HERO_PAGE_SHADOW.opacity * ramp(frame, 1752, 1776)}
      />
      <Plane
        key={revealed ? "p17" : "p16"}
        plateSrc={revealed ? PLATE_FILES.p17 : PLATE_FILES.p16}
        crop={REGIONS.page1}
        pose={page}
        transformOrigin="50% 50%"
        borderRadius={HERO_PAGE_SHADOW.borderRadius}
      />
    </>
  );
};

// ---------------------------------------------------------------------------
// Evidence panel: a drawer out of the page, then the card AI 1 and AI 2 peel from
// ---------------------------------------------------------------------------

const centered = (width: number, height: number, z: number, rx = 0): Pose => ({
  x: -width / 2,
  y: -height / 2,
  z,
  rx,
});

/**
 * Clip that hides everything left of the screen line `edge`, in the local px of a panel
 * centered on (cx, z) and turned by `ry`. Negative values leave the shadow alone.
 */
function drawerClip(edge: number, cx: number, z: number, ry: number): string {
  const rad = (ry * Math.PI) / 180;
  const e = edge - 960;
  // Solve 960 + (cx + u cos - 960) P / (P - z + u sin) = edge for u.
  const u =
    (e * (PERSPECTIVE - z) - PERSPECTIVE * (cx - 960)) /
    (PERSPECTIVE * Math.cos(rad) - e * Math.sin(rad));
  const left = Math.max(-100, u + PANEL.width / 2);
  return `inset(-100px -100px -100px ${left.toFixed(3)}px)`;
}

const EvidencePanel: FC<{ readonly frame: number }> = ({ frame }) => {
  const open = ramp(frame, 1778, 1830, glide);
  const go = exitAt(frame);
  const edge = mendezRightEdge(Math.min(frame, EXIT.start));
  const left = lerp(edge - PANEL.width, PANEL_REST.x, open);

  const centerX = lerp(left + PANEL.width / 2, 960, go);
  const centerY = lerp(PANEL_REST.y + PANEL.height / 2, twoAiPoseAt(frame).centerY, go);
  // Lifts out of the page, then arcs toward the viewer on its way to the center.
  const z =
    lerp(lerp(-10, PANEL_REST.z, open), 0, go) + 120 * Math.sin(Math.PI * go);
  const ry = -10 * (1 - open);

  // P17 panel to the AI 1 card: resize, let the old face go, bring the new one in.
  const morph = ramp(frame, 1956, 1986);
  const width = lerp(PANEL.width, TWO_AI_CARD.width, morph);
  const height = lerp(PANEL.height, TWO_AI_CARD.height, morph);
  // Barely overlapped, so the two sets of text never read on top of each other.
  const oldFace = 1 - ramp(frame, 1972, 1985);
  const newFace = ramp(frame, 1982, STACKED);

  const shade = 96 * ramp(frame, 1874, 1912);
  const clip = open < 1 ? { clipPath: drawerClip(edge, centerX, z, ry) } : {};

  return (
    <div style={groupStyle({ x: centerX, y: centerY, z, ry })}>
      <Plane
        width={width}
        height={height}
        pose={centered(width, height, -1)}
        borderRadius={PANEL.radius}
        boxShadow={TWO_AI_SHADOW}
        opacity={ramp(open, 0, 0.3)}
        backfaceHidden
        {...clip}
      />
      {/* Mounted while the blinded cover still hides it completely. */}
      {frame >= 1860 ? (
        <Plane
          width={width}
          height={height}
          pose={centered(width, height, 0)}
          transformOrigin="50% 50%"
          borderRadius={PANEL.radius}
          background={APP_THEME.light.tray}
          backfaceHidden
        >
          {newFace > 0 ? (
            <div
              style={{
                position: "absolute",
                left: (width - TWO_AI_CARD.width) / 2,
                top: (height - TWO_AI_CARD.height) / 2,
                opacity: newFace,
              }}
            >
              <TwoAiCardFace side={1} />
            </div>
          ) : null}
          {oldFace > 0 ? (
            <Plane
              plateSrc={PLATE_FILES.p17}
              crop={PANEL_CROP}
              width={PANEL.width}
              height={PANEL.height}
              // Narrows with the card, so its right column is never cut off.
              pose={{ x: 0, y: 0, scale: width / PANEL.width }}
              borderRadius={PANEL.radius}
              border={`1px solid ${APP_THEME.light.hairline}`}
              opacity={oldFace}
            />
          ) : null}
        </Plane>
      ) : null}
      {/* Unmounted past edge-on (rx 96), where its back is culled. */}
      {frame < 1912 ? (
        <Plane
          plateSrc={PLATE_FILES.p16}
          crop={PANEL_CROP}
          width={PANEL.width}
          height={PANEL.height}
          pose={centered(PANEL.width, PANEL.height, 1, shade)}
          transformOrigin="50% 0%"
          borderRadius={PANEL.radius}
          border={`1px solid ${APP_THEME.light.hairline}`}
          backfaceHidden
          {...clip}
        />
      ) : null}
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
  const exit = exitAt(frame);

  return (
    <>
      {KEYS.map((entry, index) => {
        const enter = ramp(frame, 1800 + index * 4, 1826 + index * 4, glide);
        // Starts below the frame.
        const y = KEY_Y + 330 * (1 - enter) + 360 * exit;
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
              transform: poseTransform({ x: entry.x - 880 * exit, y, z: -160 * exit, rz: -4 * exit }),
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
    {/* Starts fully behind the Lindholm sheet. */}
    {frame >= 1746 && frame < EXIT.end ? <MendezPage frame={frame} /> : null}
    {/* Gone once it has left the frame to the left. */}
    {frame < 1812 ? <FiledPage frame={frame} /> : null}
    {/* Mounts fully inside the drawer mouth; becomes the AI 1 card. */}
    {frame >= 1778 && frame < STACKED ? <EvidencePanel frame={frame} /> : null}
    {frame >= STACKED ? <TwoAiCards pose={twoAiPoseAt(frame)} /> : null}
    {frame >= 1800 && frame < EXIT.end ? <DecisionKeys frame={frame} /> : null}
  </>
);
