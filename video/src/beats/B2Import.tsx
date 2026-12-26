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
  RECORD_PILL,
  RECORD_SOURCES,
  RecordPill,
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

/**
 * Where the three exports wait while their records leave: below the PDF row, centered on the
 * gaps between papers, with every record that will be picked still in frame.
 */
const EXPORT_REST = { x: [588, 960, 1332], top: 852, scale: 0.8 } as const;

/** A shove that peaks at 1 six frames in and is gone by 44: recoil and landing weight. */
const shove = (t: number): number =>
  t <= 0 ? 0 : (t / 6) * Math.exp(1 - t / 6) * (1 - ramp(t, 24, 44));

function deckPose(frame: number, index: number, slot: DeckSlot, doc: BlueDocState) {
  const fan = ramp(frame, 318, 348, glide);
  const flip = ramp(frame, 318 + index * 6, 348 + index * 6, smootherstep);
  const isFolder = slot.kind === "folder";
  // The folder leaves once its last paper is out; the exports stay until all four records match.
  const drop = isFolder
    ? ramp(frame, 468, 540, smootherstep)
    : ramp(frame, 548 + index * 4, 592 + index * 4, smootherstep);
  const back = ramp(frame, 436, 456, smootherstep);
  const rest = isFolder ? 0 : ramp(frame, 432 + index * 3, 470 + index * 3, glide);
  // Each record that launches kicks its export up toward the viewer.
  const kick = RECORD_SOURCES.reduce(
    (sum, record, i) => sum + (record.kind === slot.kind ? shove(frame - (landAt(i) - 36)) : 0),
    0,
  );
  const restY = EXPORT_REST.top + (SOURCE_CARD.height / 2) * EXPORT_REST.scale;

  return {
    cx: lerp(doc.cx + slot.dx * fan, EXPORT_REST.x[index] ?? doc.cx, rest),
    cy: lerp(doc.cy + slot.dy * fan, restY, rest) + (isFolder ? 760 : 300) * drop - 7 * kick,
    scale: lerp(1, EXPORT_REST.scale, rest) * (1 + 0.018 * kick),
    // Stacked 0.6 px apart, lifted toward the viewer while turning over.
    z: doc.z - 0.6 * index + 160 * Math.sin(Math.PI * flip) - 30 * back + 20 * kick,
    ry: 180 * (1 - flip),
    rz: slot.rz * fan * (1 - rest) + (index === 1 ? 1.1 : -1.1) * kick,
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
              scale: pose.scale,
            }),
            backfaceVisibility: "hidden",
            WebkitBackfaceVisibility: "hidden",
          }}
        >
          <SourceCard
            kind={slot.kind}
            picked={RECORD_SOURCES.map((_, i) => ramp(frame, landAt(i) - 46, landAt(i) - 34))}
          />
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
// Records
// ---------------------------------------------------------------------------

/** Frame record `index` seats in its PDF's foot. The match clicks in `sfx-stem` use the same frames. */
const landAt = (index: number): number => 502 + index * 8;
/** Frames a record spends climbing from its export to the foot. */
const CLIMB = 30;

/** Center of every resting paper's foot. */
const FOOT_Y = ROW_Y + PAPER_CARD.height / 2 - PAPER_CARD.foot / 2;

/** The record rises off its row in the export, swings across, then climbs into the PDF's foot. */
function recordPose(frame: number, index: number) {
  const record = RECORD_SOURCES[index] ?? RECORD_SOURCES[0];
  const deckIndex = DECK.findIndex((slot) => slot.kind === record.kind);
  const card = deckPose(frame, deckIndex, DECK[deckIndex] ?? DECK[0], blueDocAt(frame));
  const land = landAt(index);
  // Across finishes first, so the last stretch into the foot is straight up.
  const across = ramp(frame, land - 34, land - 7, glide);
  const up = ramp(frame, land - CLIMB, land, smootherstep);
  const rowY = record.rowTop + record.rowHeight / 2 - SOURCE_CARD.height / 2;

  return {
    cx: lerp(card.cx, ROW_X[index] ?? ROW_X[0], across),
    cy: lerp(card.cy + rowY * card.scale, FOOT_Y, up),
    // Parallel to the papers and always in front of them.
    z: lerp(card.z + 4, 3, up) + 70 * Math.sin(Math.PI * up),
    scale: lerp(0.74, 1, across),
  };
}

/** The arriving record pushes the filename out: the roll is the pill's own last 74 px of travel. */
const rollAt = (frame: number, index: number): number => {
  // Until it climbs, the record is wherever its export is, which can be level with the foot.
  if (frame <= landAt(index) - CLIMB) return 0;
  return 1 - Math.min(1, Math.max(0, (recordPose(frame, index).cy - FOOT_Y) / PAPER_CARD.foot));
};

const checkAt = (frame: number, index: number): number =>
  ramp(frame, landAt(index) + 13, landAt(index) + 27);

/** The paper takes the weight of its record: down 7 px and back. The pill and ring ride along. */
const seatAt = (frame: number, index: number): number => 7 * shove(frame - landAt(index));

const FlyingRecord: FC<{ readonly frame: number; readonly index: number }> = ({ frame, index }) => {
  const land = landAt(index);
  const record = RECORD_SOURCES[index];
  const slot = FOLDER_SLOTS[index];
  // Grows out of its lit row while the row is still, so it needs no fade.
  const born = ramp(frame, land - 46, land - 36);
  // The capsule draws back to its mark, uncovering the citation, and the mark turns into the tick.
  const retract = ramp(frame, land + 3, land + 15);
  const close = 1 - ramp(frame, land + 13, land + 20);
  if (!record || !slot || born <= 0 || close <= 0) return null;
  const pose = recordPose(frame, index);

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: RECORD_PILL.width,
        height: RECORD_PILL.height,
        transformOrigin: "50% 50%",
        transform: poseTransform({
          x: pose.cx - RECORD_PILL.width / 2,
          y: pose.cy - RECORD_PILL.height / 2 + seatAt(frame, index),
          z: pose.z,
          scale: pose.scale * born,
        }),
      }}
    >
      <RecordPill
        record={record}
        citation={slot.paper.citation}
        retract={retract}
        close={close}
      />
    </div>
  );
};

/** One green ring leaving the foot as its record seats. SVG, so the moving edge stays subpixel. */
const MatchRing: FC<{ readonly frame: number; readonly index: number }> = ({ frame, index }) => {
  const u = ramp(frame, landAt(index) - 2, landAt(index) + 30, glide);
  if (u <= 0 || u >= 1) return null;
  const grow = 16 * u;
  const pad = 24;
  const { width, foot } = PAPER_CARD;

  return (
    <svg
      width={width + 2 * pad}
      height={foot + 2 * pad}
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        display: "block",
        transformOrigin: "50% 50%",
        transform: poseTransform({
          x: (ROW_X[index] ?? ROW_X[0]) - width / 2 - pad,
          y: FOOT_Y - foot / 2 - pad + seatAt(frame, index),
          z: 2,
        }),
        opacity: Math.min(1, u * 5) * (1 - u),
      }}
    >
      <rect
        x={pad - grow}
        y={pad - grow}
        width={width + 2 * grow}
        height={foot + 2 * grow}
        rx={PAPER_CARD.radius + grow}
        fill="none"
        stroke={COLORS.greenLight}
        strokeWidth="4"
      />
    </svg>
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
    cy: lerp(from.y, ROW_Y, u) - 80 * arc + seatAt(frame, index),
    scale: lerp(FOLDER_PAPER_SCALE, 1, u),
    ry: from.ry,
    rz: from.rz * (1 - u),
    z: from.z * (1 - u) + 140 * arc,
    roll: rollAt(frame, index),
    check: checkAt(frame, index),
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
      check={pose.check}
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
            check={flight.check}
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
    {RECORD_SOURCES.map((record, index) => (
      <MatchRing key={record.author} frame={frame} index={index} />
    ))}
    {RECORD_SOURCES.map((record, index) => (
      <FlyingRecord key={record.author} frame={frame} index={index} />
    ))}
  </>
);
