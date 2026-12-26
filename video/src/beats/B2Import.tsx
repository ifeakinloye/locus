import type { FC } from "react";

import { BlueDoc } from "../components/BlueDoc";
import {
  HERO_PAGE_SHADOW,
  LINDHOLM,
  OTHER_PAPERS,
  PAPER_CARD,
  PageImage,
  PaperCard,
  PaperFoot,
} from "../components/PaperCard";
import {
  FOLDER_PAPER_SCALE,
  FOLDER_SLOTS,
  FolderPocket,
  SOURCE_CARD,
  SourceCard,
  type FolderSlot,
  type SourceKind,
} from "../components/SourceCard";
import { appCameraAt, blueDocAt, type BlueDocState } from "../lib/handoffs";
import { glide, lerp, poseTransform, ramp, smootherstep } from "../lib/motion";
import { REGIONS } from "../lib/plates";
import { COLORS, SHADOWS } from "../lib/tokens";
import { AppWorld } from "../three/AppWorld";
import { IntroIcon } from "./B1Intro";

// ---------------------------------------------------------------------------
// Deck
// ---------------------------------------------------------------------------

interface DeckSlot {
  readonly kind: SourceKind;
  readonly dx: number;
  readonly dy: number;
  readonly rz: number;
}

const DECK: readonly [DeckSlot, DeckSlot, DeckSlot, DeckSlot] = [
  { kind: "covidence", dx: -510, dy: 34, rz: -8 },
  { kind: "rayyan", dx: -170, dy: 0, rz: -2.6 },
  { kind: "ris", dx: 170, dy: 0, rz: 2.6 },
  { kind: "folder", dx: 510, dy: 34, rz: 8 },
];

/** The card faces, folder papers and pocket mount at ry = 180°, where backfaces are hidden. */
const FACES_IN = 318;

function deckPose(frame: number, index: number, slot: DeckSlot, doc: BlueDocState) {
  const fan = ramp(frame, 318, 348, glide);
  const flip = ramp(frame, 318 + index * 6, 348 + index * 6, smootherstep);
  const isFolder = slot.kind === "folder";
  // The three exports leave first; the folder waits until its last paper is out.
  const drop = isFolder
    ? ramp(frame, 468, 540, smootherstep)
    : ramp(frame, 436 + index * 4, 508 + index * 4, smootherstep);
  const back = ramp(frame, 436, 456, smootherstep);

  return {
    cx: doc.cx + slot.dx * fan,
    cy: doc.cy + slot.dy * fan + 760 * drop,
    // Stacked 0.6 px apart, lifted toward the viewer while turning over.
    z: doc.z - 0.6 * index + 160 * Math.sin(Math.PI * flip) - 30 * back,
    ry: 180 * (1 - flip),
    rz: slot.rz * fan,
    flip,
    drop,
  };
}

const DeckCard: FC<{ readonly frame: number; readonly index: number; readonly slot: DeckSlot }> = ({
  frame,
  index,
  slot,
}) => {
  // Before the fan the stack is one card, so f300..318 matches B1's single block.
  if (index > 0 && frame < FACES_IN) return null;
  const doc = blueDocAt(frame);
  const pose = deckPose(frame, index, slot, doc);
  // Off the bottom of the frame.
  if (pose.drop >= 1) return null;

  return (
    <>
      {/* Blue back: rotated 180° from the face, so its roll is mirrored. Hidden once face up. */}
      {pose.flip < 1 ? (
        <BlueDoc
          state={{ ...doc, cx: pose.cx, cy: pose.cy, z: pose.z }}
          idPrefix={index === 0 ? "bdoc" : `bdoc-${index}`}
          ry={pose.flip > 0 ? pose.ry - 180 : 0}
          rz={pose.flip > 0 ? -pose.rz : pose.rz}
          opacity={index === 0 ? 1 : ramp(frame, 318, 330)}
          backfaceHidden={pose.flip > 0}
        />
      ) : null}
      {frame >= FACES_IN ? (
        <div
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            width: SOURCE_CARD.width,
            height: SOURCE_CARD.height,
            transformOrigin: "50% 50%",
            transform: poseTransform({
              x: pose.cx - SOURCE_CARD.width / 2,
              y: pose.cy - SOURCE_CARD.height / 2,
              z: pose.z,
              ry: pose.ry,
              rz: pose.rz,
            }),
            backfaceVisibility: "hidden",
            WebkitBackfaceVisibility: "hidden",
          }}
        >
          <SourceCard kind={slot.kind} />
        </div>
      ) : null}
    </>
  );
};

const ROW_X = [402, 774, 1146, 1518] as const;
const ROW_Y = 620;

/**
 * Stage pose of a point fixed to the folder card: card-local (x, y), `dz` in front of its face.
 * Follows the card through its flip; ignores the later slide, which the papers do not share.
 */
function onFolder(frame: number, x: number, y: number, dz: number) {
  const card = deckPose(frame, 3, DECK[3], blueDocAt(frame));
  const a = (card.rz * Math.PI) / 180;
  const b = (card.ry * Math.PI) / 180;
  const ox = x - SOURCE_CARD.width / 2;
  const oy = y - SOURCE_CARD.height / 2;
  const rx = ox * Math.cos(a) - oy * Math.sin(a);
  const ry = ox * Math.sin(a) + oy * Math.cos(a);
  const baseZ = -1.8 + 160 * Math.sin(Math.PI * card.flip);

  return {
    x: 960 + DECK[3].dx * ramp(frame, 318, 348, glide) + rx * Math.cos(b) + dz * Math.sin(b),
    y: 612 + DECK[3].dy * ramp(frame, 318, 348, glide) + ry,
    z: baseZ - rx * Math.sin(b) + dz * Math.cos(b),
    ry: card.ry,
    rz: card.rz,
  };
}

/** The folder's front pocket, above the papers until it has dropped open. */
const PocketPlane: FC<{ readonly frame: number }> = ({ frame }) => {
  const open = ramp(frame, 432, 448, smootherstep);
  // Zero height once fully open.
  if (frame < FACES_IN || open >= 1) return null;
  const at = onFolder(frame, SOURCE_CARD.width / 2, SOURCE_CARD.height / 2, 8);

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: SOURCE_CARD.width,
        height: SOURCE_CARD.height,
        transformOrigin: "50% 50%",
        transform: poseTransform({
          x: at.x - SOURCE_CARD.width / 2,
          y: at.y - SOURCE_CARD.height / 2,
          z: at.z,
          ry: at.ry,
          rz: at.rz,
        }),
        backfaceVisibility: "hidden",
        WebkitBackfaceVisibility: "hidden",
      }}
    >
      <FolderPocket open={open} />
    </div>
  );
};

// ---------------------------------------------------------------------------
// Papers
// ---------------------------------------------------------------------------

/** Card center, scale and angle of paper `index`: in the folder, flying, or resting in the row. */
function flightPose(frame: number, index: number, slot: FolderSlot) {
  const u = ramp(frame, 446 + index * 8, 492 + index * 8, glide);
  const from = onFolder(frame, slot.x, slot.y, 4 - index);
  const arc = Math.sin(Math.PI * u);

  return {
    cx: lerp(from.x, ROW_X[index] ?? ROW_X[0], u),
    cy: lerp(from.y, ROW_Y, u) - 80 * arc,
    scale: lerp(FOLDER_PAPER_SCALE, 1, u),
    ry: from.ry,
    rz: from.rz * (1 - u),
    z: from.z * (1 - u) + 140 * arc,
    roll: ramp(frame, 480 + index * 8, 504 + index * 8, smootherstep),
  };
}

const DROP_RZ = [-6, 5, 9] as const;

/** Mendez, Bauer, Kowalski: out of the folder, rest, then fall away while Lindholm grows. */
const RowPaper: FC<{ readonly frame: number; readonly index: 1 | 2 | 3 }> = ({ frame, index }) => {
  const slot = FOLDER_SLOTS[index];
  const fall = ramp(frame, 656 + index * 4, 714 + index * 4, smootherstep);
  // Off the bottom of the frame.
  if (frame < FACES_IN || fall >= 1) return null;
  const pose = flightPose(frame, index, slot);

  return (
    <PaperCard
      paper={OTHER_PAPERS[index - 1] ?? slot.paper}
      roll={pose.roll}
      backfaceHidden={frame < 660}
      pose={{
        x: pose.cx - PAPER_CARD.width / 2 + 30 * index * fall,
        y: pose.cy - PAPER_CARD.height / 2 + 940 * fall,
        z: pose.z - 160 * fall,
        rx: 35 * fall,
        ry: pose.ry,
        rz: pose.rz + (DROP_RZ[index - 1] ?? 0) * fall,
        scale: pose.scale,
      }}
    />
  );
};

/** Lindholm's screen placement at f732, as the B3 camera sees world Page 1. */
const HERO_END = { centerX: 960, top: 210, pixelScale: 0.5 } as const;

/**
 * The Lindholm card. Its page is the app world's Page 1 plane from the start (seen small and
 * cropped under the fixed f732 camera), so the lift into B3 never swaps elements.
 */
const HeroPaper: FC<{ readonly frame: number }> = ({ frame }) => {
  if (frame < FACES_IN) return null;

  const flight = flightPose(frame, 0, FOLDER_SLOTS[0]);
  const lift = ramp(frame, 660, 732, glide);
  const s0 = PAPER_CARD.scale;

  // Screen px per plate px, and the same relative to the resting card.
  const pixelScale = lerp(s0 * flight.scale, HERO_END.pixelScale, lift);
  const q = pixelScale / s0;
  const rz = flight.rz;
  const z = flight.z + 80 * Math.sin(Math.PI * lift);
  const centerX = lerp(flight.cx, HERO_END.centerX, lift);
  const restTop = flight.cy - (PAPER_CARD.height / 2) * flight.scale;
  const centerY = lerp(restTop, HERO_END.top, lift) + (PAPER_CARD.height / 2) * q;

  const ry = flight.ry;
  // Backfaces matter only during the flip; the property is dropped mid-lift, under motion, so
  // the f732 planes are styled exactly like B3's.
  const backface = frame < 690 ? "hidden" : "visible";

  // Stage position of a card-local point (card px, relative to the card's top-left corner).
  const a = (rz * Math.PI) / 180;
  const b = (ry * Math.PI) / 180;
  const at = (localX: number, localY: number) => {
    const dx = (localX - PAPER_CARD.width / 2) * q;
    const dy = (localY - PAPER_CARD.height / 2) * q;
    const turnedX = dx * Math.cos(a) - dy * Math.sin(a);
    return {
      x: centerX + turnedX * Math.cos(b),
      y: centerY + dx * Math.sin(a) + dy * Math.cos(a),
      z: z - turnedX * Math.sin(b),
    };
  };
  const corner = at(0, 0);

  // Screen -> app-world coordinates under the f732 camera.
  const camera = appCameraAt(732);
  const originX = 960 + (1440 - camera.x) * camera.z;
  const originY = camera.top + 900 * camera.z;
  const world = {
    x: 1440 + (corner.x - originX) / camera.z,
    y: 900 + (corner.y - originY) / camera.z,
    scale: pixelScale / camera.z,
  };

  const pageWidth = REGIONS.page1.width;
  const pageHeight = REGIONS.page1.height;
  const hiddenRows = (pageHeight - PAPER_CARD.cropHeight) * (1 - lift);
  const radius = (PAPER_CARD.radius / s0) * (1 - lift);
  const fullPageHeight = pageHeight * s0;
  const outlineHeight = lerp(PAPER_CARD.height, fullPageHeight, lift);
  const footTop = lerp(PAPER_CARD.pageHeight, fullPageHeight - PAPER_CARD.foot, lift);
  const footCorner = at(0, footTop);

  return (
    <>
      {/* Card shadow, fading out as the card becomes a page. */}
      {lift < 1 ? (
        <div
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            width: PAPER_CARD.width,
            height: outlineHeight,
            transformOrigin: "0 0",
            transform: poseTransform({ x: corner.x, y: corner.y, z: corner.z - 1, ry, rz, scale: q }),
            backfaceVisibility: backface,
            borderRadius: PAPER_CARD.radius,
            boxShadow: SHADOWS.popover,
            opacity: 1 - lift,
          }}
        />
      ) : null}
      {/* Foot: the growing page covers it completely by f732, then it unmounts. */}
      {lift < 1 ? (
        <div
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            width: PAPER_CARD.width,
            height: PAPER_CARD.foot,
            transformOrigin: "0 0",
            transform: poseTransform({
              x: footCorner.x,
              y: footCorner.y,
              z: footCorner.z - 0.5,
              ry,
              rz,
              scale: q,
            }),
            backfaceVisibility: backface,
            borderRadius: `0 0 ${PAPER_CARD.radius}px ${PAPER_CARD.radius}px`,
            overflow: "hidden",
          }}
        >
          {/* The words leave first, so the page never slices through them. */}
          <PaperFoot
            paper={LINDHOLM}
            roll={flight.roll}
            textOpacity={1 - ramp(lift, 0, 0.3, smootherstep)}
          />
        </div>
      ) : null}
      <AppWorld camera={camera}>
        {lift > 0 ? (
          <div
            style={{
              position: "absolute",
              left: 0,
              top: 0,
              width: pageWidth,
              // Height, not a clip, so the shadow already sits under the last row at f732.
              height: pageHeight - hiddenRows,
              transformOrigin: "0 0",
              transform: poseTransform({
                x: world.x,
                y: world.y,
                z: corner.z / camera.z - 1.6 * (1 - lift),
                ry,
                rz,
                scale: world.scale,
              }),
              borderRadius: HERO_PAGE_SHADOW.borderRadius,
              boxShadow: HERO_PAGE_SHADOW.boxShadow,
              opacity: HERO_PAGE_SHADOW.opacity * lift,
            }}
          />
        ) : null}
        <div
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            width: pageWidth,
            height: pageHeight,
            transformOrigin: "0 0",
            transform: poseTransform({
              x: world.x,
              y: world.y,
              z: 0.02 + corner.z / camera.z,
              ry,
              rz,
              scale: world.scale,
            }),
            backfaceVisibility: backface,
            overflow: "hidden",
            // Lands on the same white, rounded sheet as B3's `Page1Sheet`.
            background: COLORS.white,
            borderRadius: HERO_PAGE_SHADOW.borderRadius * lift,
            clipPath:
              lift < 1
                ? `inset(0 0 ${hiddenRows.toFixed(3)}px 0 round ${radius.toFixed(3)}px ${radius.toFixed(3)}px 0 0)`
                : undefined,
          }}
        >
          <PageImage plate={LINDHOLM.plate} />
        </div>
      </AppWorld>
    </>
  );
};

/** B2 · Import · global f300..732 (and f732 itself, identical to B3's first frame). */
export const B2Import: FC<{ readonly frame: number }> = ({ frame }) => (
  <>
    <IntroIcon frame={frame} />
    {DECK.map((slot, index) => (
      <DeckCard key={slot.kind} frame={frame} index={index} slot={slot} />
    ))}
    <HeroPaper frame={frame} />
    <RowPaper frame={frame} index={1} />
    <RowPaper frame={frame} index={2} />
    <RowPaper frame={frame} index={3} />
    <PocketPlane frame={frame} />
  </>
);
