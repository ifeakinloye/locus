/**
 * B3 · Explode, then fold open · global f732..1036 · Signature A.
 *
 * Keyword flags and criteria separate from the paper, then the layers flatten while the app
 * physically folds open around the page. Flat and identical to B2 at f732 and to B4 at f1036.
 */
import type { FC } from "react";

import { HERO_PAGE_SHADOW } from "../components/PaperCard";
import { appCameraAt } from "../lib/handoffs";
import { ramp } from "../lib/motion";
import { KEYWORD_FLAGS, PLATE_FILES, REGIONS } from "../lib/plates";
import { SHADOWS } from "../lib/tokens";
import { AppWorld } from "../three/AppWorld";
import { Hairline3D, type Vec3 } from "../three/Hairline3D";
import { AppChrome, Page1Sheet, panelClip } from "../three/PageStrip";
import { Plane } from "../three/Plane";

const { page1, rightPanel } = REGIONS;

const SHEET = { x: page1.x, y: page1.y, width: page1.width, height: 1000 } as const;
const SHEET_CORNERS = [
  { x: SHEET.x, y: SHEET.y },
  { x: SHEET.x + SHEET.width, y: SHEET.y },
  { x: SHEET.x, y: SHEET.y + SHEET.height },
  { x: SHEET.x + SHEET.width, y: SHEET.y + SHEET.height },
] as const;

/**
 * Criteria rows (panel-local y) and the phrase each one meets. Lines leave from the panel's left
 * edge: they run backwards in depth, so starting any further in would pass behind the panel.
 */
const CONNECTORS = [
  { id: "population", rowY: 501, flag: KEYWORD_FLAGS.red, draw: 852, retract: 908 },
  { id: "rct", rowY: 667, flag: KEYWORD_FLAGS.green, draw: 864, retract: 914 },
] as const;

export const B3Explode: FC<{ readonly frame: number }> = ({ frame }) => {
  // Four separate controls. Merging any two makes the closed window flash at f732.
  const flatten = ramp(frame, 936, 1024);
  /** Keyword sheet depth. */
  const e = ramp(frame, 744, 828) - flatten;
  /** Criteria panel swinging out from behind the page. */
  const fold = 1 - ramp(frame, 744, 804);
  /** Criteria panel floating forward. */
  const out = ramp(frame, 776, 828) - flatten;
  /** How closed the app is. At 1 only the paper shows. */
  const c = 1 - flatten;

  const sheetZ = 300 * e + 0.04;
  const panel = {
    x: rightPanel.x - 164 * c - 396 * out,
    y: -60 * out,
    z: 620 * out - 6 * fold + 0.06,
    ry: 180 * fold,
  };

  return (
    <AppWorld camera={appCameraAt(frame)}>
      <AppChrome c={c} />

      {c > 0 ? (
        <Plane
          width={page1.width}
          height={page1.height}
          pose={{ x: page1.x, y: page1.y }}
          borderRadius={HERO_PAGE_SHADOW.borderRadius}
          boxShadow={HERO_PAGE_SHADOW.boxShadow}
          opacity={HERO_PAGE_SHADOW.opacity * c}
        />
      ) : null}
      <Page1Sheet />

      {/* Keyword sheet. At e = 0 it is transparent and its flags sit on identical pixels. */}
      {e > 0 ? (
        <>
          {SHEET_CORNERS.map((corner) => (
            <Hairline3D
              key={`${corner.x}-${corner.y}`}
              from={{ ...corner, z: 0.03 }}
              to={{ ...corner, z: sheetZ }}
            />
          ))}
          <Plane
            width={SHEET.width}
            height={SHEET.height}
            pose={{ x: SHEET.x, y: SHEET.y, z: sheetZ }}
            borderRadius={HERO_PAGE_SHADOW.borderRadius}
            background="rgba(255, 255, 255, 0.42)"
            border="2px solid rgba(37, 99, 235, 0.35)"
            opacity={e}
          />
          {Object.entries(KEYWORD_FLAGS).map(([id, flag]) => (
            <Plane
              key={id}
              plateSrc={PLATE_FILES.p01}
              crop={flag}
              pose={{ x: flag.x, y: flag.y, z: sheetZ + 0.04 }}
              borderRadius={6}
            />
          ))}
        </>
      ) : null}

      {/* Criteria panel. Hinged on its left edge, it first shows exactly edge-on. */}
      {out > 0 ? (
        <Plane
          width={rightPanel.width}
          height={rightPanel.height - (456 + 700) * c}
          pose={{ ...panel, y: panel.y + 456 * c, z: panel.z - 12 }}
          borderRadius={28}
          boxShadow={SHADOWS.windowFloating}
          backfaceHidden
          opacity={0.6 * out * c}
        />
      ) : null}
      {fold < 1 ? (
        <Plane
          plateSrc={PLATE_FILES.p01}
          crop={rightPanel}
          pose={panel}
          clipPath={panelClip(c)}
          backfaceHidden
        />
      ) : null}

      {/* Each criterion reaches for its phrase in the full text (offset cleanly off planes so Chrome's 3D BSP never clips the card). */}
      {CONNECTORS.map(({ id, rowY, flag, draw, retract }) => {
        const from: Vec3 = { x: panel.x - 10, y: panel.y + rowY, z: panel.z - 8 };
        const to: Vec3 = {
          x: flag.x + flag.width,
          y: flag.y + flag.height / 2,
          z: sheetZ + 4,
        };
        return (
          <Hairline3D
            key={id}
            from={from}
            to={to}
            color="rgba(10, 10, 11, 0.55)"
            progress={ramp(frame, draw, draw + 24) - ramp(frame, retract, retract + 18)}
          />
        );
      })}
    </AppWorld>
  );
};
