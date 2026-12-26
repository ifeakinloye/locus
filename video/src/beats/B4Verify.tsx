/**
 * B4 · Verify · global f1036..1716 · Signature B.
 *
 * One camera, no cuts: into the criteria panel, four verdicts land, then one pan and push to
 * the exact quote on page 1 and a scroll to the exact quote on page 2.
 */
import type { FC } from "react";

import { Cursor, cursorFeel, type CursorFeel, type HoverWindow } from "../components/Cursor";
import { VerdictRows } from "../components/VerdictRows";
import { appCameraAt, type AppCameraState } from "../lib/handoffs";
import {
  glide,
  poseTransform,
  ramp,
  type Point,
} from "../lib/motion";
import { COLORS, FONTS } from "../lib/tokens";
import { VIDEO } from "../lib/video";
import { AppWorld } from "../three/AppWorld";
import { AppChrome, CHROME_DROP_FRAME, PageStrip } from "../three/PageStrip";
import { Plane } from "../three/Plane";

// ---------------------------------------------------------------------------
// Cursor
// ---------------------------------------------------------------------------

/** World targets: they project to screen (960, 412) at f1112 and (651, 460) at f1360. */
const ANALYZE: Point = { x: 2508, y: 277.5 };
const CHIP_P1: Point = { x: 2270.3, y: 207.7 };
/** Screen points. Between clicks the pointer waits on the canvas, clear of the verdicts. */
const ENTRY: Point = { x: 1760, y: 1160 };
const REST: Point = { x: 1580, y: 720 };

/** The pointer swells as it lands on a target. The chip never lets go: the pan carries it off. */
const HOVERS: readonly HoverWindow[] = [
  { enter: 1102, arrive: 1112, leave: 1130, gone: 1142 },
  { enter: 1350, arrive: 1360, leave: 9000, gone: 9001 },
];

/** World to screen while the camera is square-on, which it is for all of B4. */
const project = (camera: AppCameraState, p: Point): Point => ({
  x: 960 + (p.x - camera.x) * camera.z,
  y: camera.top + p.y * camera.z,
});

/** Straight blend with a slight sideways bow. Exactly `a` at 0 and `b` at 1. */
const travel = (a: Point, b: Point, u: number, bow: number): Point => {
  const k = Math.sin(Math.PI * u) * bow;
  return {
    x: a.x + (b.x - a.x) * u - (b.y - a.y) * k,
    y: a.y + (b.y - a.y) * u + (b.x - a.x) * k,
  };
};

function tipAt(frame: number): Point {
  const camera = appCameraAt(frame);
  const analyze = project(camera, ANALYZE);
  const chip = project(camera, CHIP_P1);

  // Targets are re-projected every frame, so an arrived cursor stays fixed to the world.
  let position = travel(ENTRY, analyze, ramp(frame, 1060, 1112, glide), 0.06);
  position = travel(position, REST, ramp(frame, 1130, 1172, glide), 0.05);
  return travel(position, chip, ramp(frame, 1318, 1360, glide), 0.06);
}

const cursorAt = (frame: number): CursorFeel =>
  cursorFeel(frame, {
    at: tipAt,
    hovers: HOVERS,
    clicks: [
      { frame: 1120, at: (f) => project(appCameraAt(f), ANALYZE) },
      { frame: 1368, at: (f) => project(appCameraAt(f), CHIP_P1) },
    ],
  });

/** In front of the verdict labels' 70 px arc, with perspective cancelled out exactly. */
const CURSOR_Z = 160;
const CURSOR_SCALE = (2400 - CURSOR_Z) / 2400;

const CursorLayer: FC<{ readonly frame: number }> = ({ frame }) => {
  if (frame < 1060) return null; // enters from below the frame
  const state = cursorAt(frame);
  if (state.position.x > VIDEO.width + 60) return null; // left with the panel during the pan

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: 0,
        height: 0,
        transformOrigin: "0 0",
        transform: poseTransform({
          x: 960 * (1 - CURSOR_SCALE),
          y: 540 * (1 - CURSOR_SCALE),
          z: CURSOR_Z,
          scale: CURSOR_SCALE,
        }),
      }}
    >
      <Cursor state={state} size={56} />
    </div>
  );
};

// ---------------------------------------------------------------------------
// Caption
// ---------------------------------------------------------------------------

const SampleCaption: FC<{ readonly frame: number }> = ({ frame }) => {
  const arrive = ramp(frame, 1140, 1160, glide);
  const opacity = arrive * (1 - ramp(frame, 1342, 1356));
  if (opacity <= 0) return null;

  return (
    <Plane
      width={380}
      height={40}
      pose={{ x: 1490, y: 1000 + 10 * (1 - arrive) }}
      opacity={opacity}
      style={{
        fontFamily: FONTS.ui,
        fontSize: 26,
        lineHeight: "36px",
        fontWeight: 500,
        letterSpacing: "-0.01em",
        whiteSpace: "nowrap",
        color: COLORS.inkSoft,
      }}
    >
      Sample paper, sped up.
    </Plane>
  );
};

// ---------------------------------------------------------------------------
// Beat
// ---------------------------------------------------------------------------

export const B4Verify: FC<{ readonly frame: number }> = ({ frame }) => {
  const camera = appCameraAt(frame);
  // Dropped while the camera rests on page 2, hundreds of px away from all of it.
  const chrome = frame < CHROME_DROP_FRAME;

  return (
    <>
      <AppWorld camera={camera}>
        {chrome ? <AppChrome c={0} /> : null}
        <PageStrip frame={frame} />
        {chrome ? <VerdictRows frame={frame} /> : null}
      </AppWorld>
      <SampleCaption frame={frame} />
      <CursorLayer frame={frame} />
    </>
  );
};
