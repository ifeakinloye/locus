import type { CSSProperties, FC } from "react";

import { HERO_PAGE_SHADOW } from "../components/PaperCard";
import {
  TWO_AI_CARD,
  TWO_AI_SHADOW,
  TwoAiCardFace,
  TwoAiCards,
  twoAiPoseAt,
} from "../components/TwoAiCards";
import { appCameraAt } from "../lib/handoffs";
import { ringDown } from "../components/Cursor";
import { glide, lerp, poseTransform, ramp, smootherstep, type Pose } from "../lib/motion";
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
/**
 * The panel turning over into the AI 1 card. An odd number of frames on purpose: edge-on falls
 * between two frames, so there is never one with no card in it.
 */
const FLIP = { start: 1954, end: 1993 } as const;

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

/** Everything P17 changes on the page: two evidence highlights and the decision pill. */
const EVIDENCE_LINES = [
  { x: 1060, y: 538, width: 376, height: 28, start: 1876 },
  { x: 819, y: 626, width: 308, height: 31, start: 1886 },
] as const;
/** The new pill and its shadow, then the pill body alone. */
const DECISION_PATCH: Box = { x: 1160, y: 1680, width: 344, height: 92 };
const DECISION_PILL: Box = { x: 1183, y: 1688, width: 298, height: 72 };
/** Hides the still pill, border included, in the shadow's own tones while the body springs. */
const DECISION_COVER: Box = { x: 1181, y: 1686, width: 302, height: 76 };
const DECISION_SURROUND = "linear-gradient(#F8F8F8, #F9F9F9 50%, #F4F4F4)";

/**
 * The page answers the key: the pill swaps on the press and springs, then the highlights are
 * drawn left to right. Flat children of the page, on the plate's own pixels once they finish.
 */
const DecisionInk: FC<{ readonly frame: number }> = ({ frame }) => {
  if (frame < 1872) return null;
  const { page1 } = REGIONS;
  const spring = 1 - 0.09 * ringDown(frame - 1872, 5, 14);

  return (
    <>
      {/* The shadow stays still and only the body springs, so no crop edge ever moves. */}
      <Plane
        plateSrc={PLATE_FILES.p17}
        crop={DECISION_PATCH}
        pose={{ x: DECISION_PATCH.x - page1.x, y: DECISION_PATCH.y - page1.y }}
      />
      {spring !== 1 ? (
        <>
          <Plane
            width={DECISION_COVER.width}
            height={DECISION_COVER.height}
            pose={{ x: DECISION_COVER.x - page1.x, y: DECISION_COVER.y - page1.y }}
            borderRadius={DECISION_COVER.height / 2}
            background={DECISION_SURROUND}
          />
          <Plane
            plateSrc={PLATE_FILES.p17}
            crop={DECISION_PILL}
            pose={{ x: DECISION_PILL.x - page1.x, y: DECISION_PILL.y - page1.y, scale: spring }}
            transformOrigin="50% 50%"
            borderRadius={DECISION_PILL.height / 2}
          />
        </>
      ) : null}
      {EVIDENCE_LINES.map(({ start, ...box }) => {
        const u = ramp(frame, start, start + 16);
        return u > 0 ? (
          <Plane
            key={box.y}
            plateSrc={PLATE_FILES.p17}
            crop={box}
            pose={{ x: box.x - page1.x, y: box.y - page1.y }}
            clipPath={`inset(0 ${((1 - u) * 100).toFixed(3)}% 0 0)`}
          />
        ) : null;
      })}
    </>
  );
};

const MendezPage: FC<{ readonly frame: number }> = ({ frame }) => {
  const page = mendezAt(frame);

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
        plateSrc={PLATE_FILES.p16}
        crop={REGIONS.page1}
        pose={page}
        transformOrigin="50% 50%"
        borderRadius={HERO_PAGE_SHADOW.borderRadius}
      >
        <DecisionInk frame={frame} />
      </Plane>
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

  // The panel is a card with AI 1 printed on its back. It turns over like a page, right edge
  // toward the viewer, and swaps faces while it is edge-on and has no width.
  const flip = ramp(frame, FLIP.start, FLIP.end, smootherstep);
  const front = flip < 0.5;
  const ry = -10 * (1 - open) + (front ? -180 * flip : 180 * (1 - flip));
  // Both faces scale evenly to one shared height, so nothing is cropped and the edge never jumps.
  const height = lerp(PANEL.height, TWO_AI_CARD.height, flip);
  const faceScale = height / (front ? PANEL.height : TWO_AI_CARD.height);
  // A face loses the light as it turns away from it.
  const dim = 0.16 * Math.sin(Math.PI * flip);

  const face = front ? PANEL : TWO_AI_CARD;
  const shade = 96 * ramp(frame, 1874, 1912);
  const clip = open < 1 ? { clipPath: drawerClip(edge, centerX, z, ry) } : {};

  return (
    <div style={groupStyle({ x: centerX, y: centerY, z, ry })}>
      <Plane
        width={face.width}
        height={face.height}
        pose={{ ...centered(face.width, face.height, -1), scale: faceScale }}
        transformOrigin="50% 50%"
        borderRadius={PANEL.radius}
        boxShadow={TWO_AI_SHADOW}
        opacity={ramp(open, 0, 0.3)}
        backfaceHidden
        {...clip}
      />
      {/* Mounted while the blinded cover still hides it completely. */}
      {frame >= 1860 ? (
        <Plane
          width={face.width}
          height={face.height}
          pose={{ ...centered(face.width, face.height, 0), scale: faceScale }}
          transformOrigin="50% 50%"
          borderRadius={PANEL.radius}
          background={APP_THEME.light.tray}
          backfaceHidden
        >
          {front ? (
            <Plane
              plateSrc={PLATE_FILES.p17}
              crop={PANEL_CROP}
              width={PANEL.width}
              height={PANEL.height}
              pose={{ x: 0, y: 0 }}
              borderRadius={PANEL.radius}
              border={`1px solid ${APP_THEME.light.hairline}`}
            />
          ) : (
            <TwoAiCardFace side={1} />
          )}
          {dim > 0 ? (
            <div style={{ position: "absolute", inset: 0, background: COLORS.ink, opacity: dim }} />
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
/** The U key bottoms out on the f1872 keystroke and is let go at f1884. */
const STRIKE = { down: 1869, bottom: 1872, up: 1884 } as const;
/** Height of the cap above its base, and how far it can travel. */
const KEY_LIP = 10;
const KEY_TRAVEL = 8;

const DecisionKeys: FC<{ readonly frame: number }> = ({ frame }) => {
  // Straight down, held, then a springy return that lifts just past rest.
  const travel =
    frame <= STRIKE.up
      ? ramp(frame, STRIKE.down, STRIKE.bottom, (u) => u * u)
      : ringDown(frame - STRIKE.up, 4, 14);
  /** Blue floods the cap from under the finger. */
  const flood = ramp(frame, STRIKE.bottom - 1, STRIKE.bottom + 7, glide);
  const pulse = ramp(frame, STRIKE.bottom, STRIKE.bottom + 26, (u) => 1 - (1 - u) ** 3);
  const exit = exitAt(frame);

  return (
    <>
      {KEYS.map((entry, index) => {
        const enter = ramp(frame, 1800 + index * 4, 1826 + index * 4, glide);
        // Starts below the frame.
        const y = KEY_Y + 330 * (1 - enter) + 360 * exit;
        const struck = entry.key === "U";
        const t = struck ? travel : 0;
        const blue = struck ? flood : 0;
        const glyph = (color: string) => (
          <div
            style={{
              position: "absolute",
              inset: 0,
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
              color,
            }}
          >
            {entry.key}
          </div>
        );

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
            {/* The base stays put on the desk: cap travel plus visible lip is always `KEY_LIP`. */}
            <div style={{ position: "relative", width: CAP, height: CAP }}>
              {struck && pulse > 0 && pulse < 1 ? (
                <div
                  style={{
                    position: "absolute",
                    inset: -30 * pulse,
                    borderRadius: 18 + 30 * pulse,
                    border: `${(4 - 3 * pulse).toFixed(3)}px solid ${COLORS.blueBright}`,
                    opacity: 0.8 * (1 - pulse),
                  }}
                />
              ) : null}
              <div
                style={{
                  position: "absolute",
                  inset: 0,
                  borderRadius: 18,
                  transform: poseTransform({ x: 0, y: KEY_LIP }),
                  background: `color-mix(in srgb, ${COLORS.blueDeep} ${(100 * blue).toFixed(2)}%, #D3D0C7)`,
                  boxShadow:
                    `0 ${(3 - 1.5 * t).toFixed(3)}px ${(6 - 2 * t).toFixed(3)}px rgba(13, 16, 22, 0.16), ` +
                    `0 ${(14 - 9 * t).toFixed(3)}px ${(28 - 16 * t).toFixed(3)}px rgba(13, 16, 22, 0.16)`,
                }}
              />
              <div
                style={{
                  position: "absolute",
                  inset: 0,
                  borderRadius: 18,
                  overflow: "hidden",
                  background: COLORS.white,
                  fontFamily: FONTS.ui,
                  fontSize: 40,
                  fontWeight: 600,
                  transform: poseTransform({ x: 0, y: KEY_TRAVEL * t }),
                }}
              >
                {glyph(COLORS.ink)}
                {blue > 0 ? (
                  <div
                    style={{
                      position: "absolute",
                      inset: 0,
                      background: COLORS.blue,
                      clipPath: `circle(${(22 + 40 * blue).toFixed(3)}px at 50% 50%)`,
                    }}
                  >
                    {glyph(COLORS.white)}
                  </div>
                ) : null}
                {/* Edge, and the dish catching light along its top until the key goes down. */}
                <div
                  style={{
                    position: "absolute",
                    inset: 0,
                    borderRadius: 18,
                    boxShadow:
                      `inset 0 0 0 1.5px rgba(10, 10, 11, ${(0.12 * (1 - blue)).toFixed(4)}), ` +
                      `inset 0 2px 0 rgba(255, 255, 255, ${(0.35 * (1 - 0.8 * Math.max(0, t))).toFixed(4)})`,
                  }}
                />
              </div>
            </div>
            <div
              style={{
                fontFamily: FONTS.ui,
                fontSize: 30,
                fontWeight: 600,
                color: `color-mix(in srgb, ${COLORS.blue} ${(100 * blue).toFixed(2)}%, ${COLORS.inkSoft})`,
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
