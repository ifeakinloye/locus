/**
 * The app's right panel (plate 2136, 0, 744×1800) across B4: unscreened criteria become
 * four verdicts. Every pixel is a crop of P01 or P08.
 *
 * A whole plate always lies underneath: P01, then P08 from f1270. Whatever leaves or has not
 * arrived is hidden by a cover in the panel's own fill, and only moving things are separate
 * planes. Chrome samples a small clipped layer at a slightly different subpixel phase than a
 * full plate, so trading static text between the two while the camera rests is a visible tick.
 * The plate change therefore happens mid-zoom, and resting pieces are never swapped back.
 */
import { Fragment, type FC } from "react";

import { glide, lerp, ramp } from "../lib/motion";
import { PLATE_FILES, REGIONS, type Box } from "../lib/plates";
import { SHADOWS } from "../lib/tokens";
import { Plane } from "../three/Plane";
import { panelClip } from "../three/PageStrip";

const panel = REGIONS.rightPanel;
const PANEL_Z = 0.06;
/** The panel's flat fill, measured from P01 and P08. */
const PANEL_FILL = "#F1F2F3";

const ANALYZE_CLICK = 1120;
const FOLD_START = 1126;
const FOLD_END = 1146;
/** All four rows have landed and the camera is still zooming. */
const PLATE_CHANGE = 1270;
const SETTLED = 1310;
const CHIP_CLICK = 1368;

/** Travelling label: the P08 box it lands in, and where P01's larger glyphs sit inside it. */
interface VerdictRow {
  readonly id: string;
  readonly lift: number;
  readonly land: number;
  /** P01 crop holding the row's dot, description, "Not judged" and divider. */
  readonly block: Box;
  /** P01 label crop. */
  readonly label: Box;
  /** P08 label box. The label's P01 glyphs start at `ink` inside it. */
  readonly home: Box;
  readonly ink: { readonly x: number; readonly y: number };
}

/**
 * P08 sets these labels 3.2% smaller than P01 (measured, all four rows), so the crop shrinks
 * by that much on the way and both plates' glyphs line up for the whole trip.
 */
const LABEL_SCALE = 0.968;

const home = (y: number): Box => ({ x: 2224, y, width: 372, height: 32 });

const ROWS: readonly VerdictRow[] = [
  {
    id: "population",
    lift: 1132, // waits for the header to start folding; the other rows travel for 30 frames
    land: 1152,
    block: { x: 2150, y: 476, width: 716, height: 152 },
    label: { x: 2190, y: 486, width: 380, height: 33 },
    home: home(272),
    ink: { x: 2, y: 0.75 },
  },
  {
    id: "rct",
    lift: 1158,
    land: 1188,
    block: { x: 2150, y: 642, width: 716, height: 152 },
    label: { x: 2190, y: 652, width: 380, height: 33 },
    home: home(333),
    ink: { x: 2, y: 0.75 },
  },
  {
    id: "telehealth",
    lift: 1194,
    land: 1224,
    block: { x: 2150, y: 808, width: 716, height: 118 },
    label: { x: 2190, y: 818, width: 380, height: 33 },
    home: home(394),
    ink: { x: 2, y: 0.75 },
  },
  {
    id: "scale",
    lift: 1230,
    land: 1260,
    block: { x: 2150, y: 940, width: 716, height: 124 },
    label: { x: 2190, y: 950, width: 380, height: 33 },
    home: home(455),
    ink: { x: 2.25, y: 0.75 },
  },
];

const TABS: Box = { x: 2140, y: 0, width: 738, height: 96 };
/** Only as wide as its content, so the flap stays inside the panel as it swings forward. */
const HEADER: Box = { x: 2388, y: 180, width: 240, height: 204 };
const SUGGESTION: Box = { x: 2150, y: 100, width: 716, height: 136 };
const CHAT: Box = { x: 2150, y: 520, width: 716, height: 310 };

/**
 * Clip that shows only `box` of a panel-sized layer. A plain rectangle on purpose: a polygon is
 * drawn through a mask, which changes the weight of the text under it.
 */
const windowTo = (box: Box): string =>
  `inset(${box.y - panel.y}px ${panel.x + panel.width - box.x - box.width}px ` +
  `${panel.y + panel.height - box.y - box.height}px ${box.x - panel.x}px)`;

/** The parts of a row that stay behind when its label lifts: dot, "Not judged", description. */
const rowWithoutLabel = ({ block, label }: VerdictRow): readonly Box[] => {
  const labelRight = label.x + label.width;
  const below = label.y + label.height;
  const height = below - block.y;
  return [
    { x: block.x, y: block.y, width: label.x - block.x, height },
    { x: labelRight, y: block.y, width: block.x + block.width - labelRight, height },
    { x: block.x, y: below, width: block.width, height: block.y + block.height - below },
  ];
};

/** Stacking inside the panel, in 0.02 px steps so no two overlapping planes are coplanar. */
const LAYER = { base: 0, cover: 1, piece: 2, fresh: 3, pressCover: 4, press: 5 } as const;
const layerZ = (layer: number): number => PANEL_Z + 0.02 * layer;

/** A piece of a plate at its own plate position. */
const PanelCrop: FC<{
  readonly src: string;
  readonly box: Box;
  readonly layer?: number;
  readonly dx?: number;
  readonly dy?: number;
  readonly scale?: number;
  readonly opacity?: number;
}> = ({ src, box, layer = LAYER.piece, dx = 0, dy = 0, scale = 1, opacity = 1 }) => (
  <Plane
    plateSrc={src}
    crop={panel}
    pose={{ x: panel.x + dx, y: panel.y + dy, z: layerZ(layer), scale }}
    transformOrigin={`${box.x - panel.x + box.width / 2}px ${box.y - panel.y + box.height / 2}px`}
    clipPath={windowTo(box)}
    opacity={opacity}
  />
);

/** The whole panel from one plate, with the window's rounded outer corners. */
const PanelPlate: FC<{ readonly src: string }> = ({ src }) => (
  <Plane
    plateSrc={src}
    crop={panel}
    pose={{ x: panel.x, y: panel.y, z: layerZ(LAYER.base) }}
    clipPath={panelClip(0)}
  />
);

/** Hides part of the plate underneath. */
const Cover: FC<{ readonly box: Box; readonly layer?: number }> = ({
  box,
  layer = LAYER.cover,
}) => (
  <Plane
    width={box.width}
    height={box.height}
    pose={{ x: box.x, y: box.y, z: layerZ(layer) }}
    background={PANEL_FILL}
  />
);

/** Down into the click, then back to rest before anything else moves. */
const pressScale = (frame: number, click: number, release: number): number =>
  1 - 0.03 * (ramp(frame, click - 5, click) - ramp(frame, click, click + release));

/** A real button crop dipping over a cover of the panel's own fill. */
const Pressable: FC<{ readonly src: string; readonly box: Box; readonly scale: number }> = ({
  src,
  box,
  scale,
}) =>
  scale >= 1 ? null : (
    <>
      <Cover box={box} layer={LAYER.pressCover} />
      <PanelCrop src={src} box={box} layer={LAYER.press} scale={scale} />
    </>
  );

/** f1126..1270, over P01: the header is gone, tabs change, rows leave and verdicts lock in. */
const JudgingLayers: FC<{ readonly frame: number }> = ({ frame }) => (
  <>
    <Cover box={HEADER} />
    <PanelCrop
      src={PLATE_FILES.p08}
      box={TABS}
      layer={LAYER.fresh}
      opacity={ramp(frame, FOLD_START, FOLD_END)}
    />
    {ROWS.map((row) => {
      const { id, lift, land, home: slot } = row;
      if (frame < lift) return null; // still the plate's own pixels
      const leave = ramp(frame, lift, lift + 14);
      const lock = ramp(frame, land - 10, land);
      return (
        <Fragment key={id}>
          <Cover box={row.block} />
          {leave < 1
            ? rowWithoutLabel(row).map((box) => (
                <PanelCrop
                  key={`${box.x}-${box.y}`}
                  src={PLATE_FILES.p01}
                  box={box}
                  dy={-8 * leave}
                  opacity={1 - leave}
                />
              ))
            : null}
          {lock > 0 ? (
            <>
              <PanelCrop
                src={PLATE_FILES.p08}
                box={{ x: 2164, y: slot.y, width: slot.x - 2164, height: slot.height }}
                layer={LAYER.fresh}
                dx={-10 * (1 - lock)}
                opacity={lock}
              />
              <PanelCrop
                src={PLATE_FILES.p08}
                box={{ x: 2756, y: slot.y, width: 104, height: slot.height }}
                layer={LAYER.fresh}
                dx={14 * (1 - lock)}
                opacity={lock}
              />
            </>
          ) : null}
        </Fragment>
      );
    })}
  </>
);

/** From f1270, over P08: the suggestion and the chat below it rise into their covered places. */
const SuggestionLayers: FC<{ readonly frame: number }> = ({ frame }) => (
  <>
    {[
      { box: SUGGESTION, arrive: ramp(frame, 1290, SETTLED, glide) },
      { box: CHAT, arrive: ramp(frame, 1293, SETTLED, glide) },
    ].map(({ box, arrive }) => (
      <Fragment key={box.y}>
        <Cover box={box} />
        {arrive > 0 ? (
          <PanelCrop src={PLATE_FILES.p08} box={box} dy={14 * (1 - arrive)} opacity={arrive} />
        ) : null}
      </Fragment>
    ))}
  </>
);

/** Margin of the panel-colored card that carries a label while it is off the surface. */
const CARD_PAD = { x: 12, y: 12 } as const;

/** One label crossing the panel in depth. Exact P01 pixels at u = 0, exact P08 pixels at u = 1. */
const TravellingLabel: FC<{ readonly frame: number; readonly row: VerdictRow }> = ({
  frame,
  row,
}) => {
  if (frame < row.lift) return null; // mount rule (d): on top of identical P01 pixels
  const u = ramp(frame, row.lift, row.land);
  const arc = Math.sin(Math.PI * u);
  const startScale = 1 / LABEL_SCALE;
  const pose = {
    x: lerp(row.label.x - row.ink.x * startScale, row.home.x, u),
    y: lerp(row.label.y - row.ink.y * startScale, row.home.y, u),
    z: PANEL_Z + 0.12 + 70 * arc,
    scale: lerp(startScale, 1, u),
  };
  // The glyph sets swap mid-flight, inside one plane, so they can never drift apart.
  const p08 = ramp(frame, lerp(row.lift, row.land, 0.35), lerp(row.lift, row.land, 0.75));

  return (
    <>
      {arc > 0.001 ? (
        <Plane
          width={row.home.width + 2 * CARD_PAD.x}
          height={row.home.height + 2 * CARD_PAD.y}
          pose={{
            ...pose,
            x: pose.x - CARD_PAD.x * pose.scale,
            y: pose.y - CARD_PAD.y * pose.scale,
            z: pose.z - 0.02,
          }}
          borderRadius={14}
          background={PANEL_FILL}
          boxShadow={SHADOWS.popover}
          opacity={arc}
        />
      ) : null}
      <Plane
        width={row.home.width}
        height={row.home.height}
        pose={pose}
        background={PANEL_FILL}
      >
        <Plane
          plateSrc={PLATE_FILES.p01}
          crop={row.label}
          pose={{ x: row.ink.x, y: row.ink.y, scale: LABEL_SCALE }}
        />
        {p08 > 0 ? (
          <Plane plateSrc={PLATE_FILES.p08} crop={row.home} pose={{ x: 0, y: 0 }} opacity={p08} />
        ) : null}
      </Plane>
    </>
  );
};

export const VerdictRows: FC<{ readonly frame: number }> = ({ frame }) => {
  const judging = frame >= FOLD_START && frame < PLATE_CHANGE;

  return (
    <>
      <PanelPlate src={frame < PLATE_CHANGE ? PLATE_FILES.p01 : PLATE_FILES.p08} />

      <Pressable
        src={PLATE_FILES.p01}
        box={REGIONS.analyzeBtn}
        scale={pressScale(frame, ANALYZE_CLICK, FOLD_START - ANALYZE_CLICK)}
      />
      {judging ? <JudgingLayers frame={frame} /> : null}

      {/* "Not screened yet" flips up on its top edge. It lifts toward the viewer (positive rx):
          the panel is opaque, so folding the other way would sink straight through it. */}
      {frame >= FOLD_START && frame < FOLD_END ? (
        <Plane
          plateSrc={PLATE_FILES.p01}
          crop={panel}
          clipPath={windowTo(HEADER)}
          transformOrigin={`0px ${HEADER.y - panel.y}px`}
          pose={{
            x: panel.x,
            y: panel.y,
            z: PANEL_Z + 0.14,
            rx: 88 * ramp(frame, FOLD_START, FOLD_END),
          }}
          backfaceHidden
        />
      ) : null}
      {judging
        ? ROWS.map((row) => <TravellingLabel key={row.id} frame={frame} row={row} />)
        : null}

      {frame >= PLATE_CHANGE ? <SuggestionLayers frame={frame} /> : null}
      <Pressable
        src={PLATE_FILES.p08}
        box={REGIONS.chipP1}
        scale={pressScale(frame, CHIP_CLICK, 8)}
      />
    </>
  );
};
