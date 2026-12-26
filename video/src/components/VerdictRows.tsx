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
import { hoverAt, popIn, pressAt, type HoverWindow } from "./Cursor";
import { PLATE_FILES, REGIONS, type Box } from "../lib/plates";
import { APP_THEME, COLORS, SHADOWS } from "../lib/tokens";
import { Plane } from "../three/Plane";
import { panelClip } from "../three/PageStrip";

const panel = REGIONS.rightPanel;
const PANEL_Z = 0.06;
/** The panel's flat fill, measured from P01 and P08. */
const PANEL_FILL = "#F1F2F3";

const FOLD_START = 1126;
const FOLD_END = 1146;
/** All four rows have landed and the camera is still zooming. */
const PLATE_CHANGE = 1270;

/** Travelling label: the P08 box it lands in, and where P01's larger glyphs sit inside it. */
interface VerdictRow {
  readonly id: string;
  readonly lift: number;
  readonly land: number;
  readonly met: boolean;
  /** Tight box of the verdict word on P08, for the pop. */
  readonly word: { readonly x: number; readonly width: number };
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
    met: false,
    word: { x: 2766, width: 85 },
    block: { x: 2150, y: 476, width: 716, height: 152 },
    label: { x: 2190, y: 486, width: 380, height: 33 },
    home: home(272),
    ink: { x: 2, y: 0.75 },
  },
  {
    id: "rct",
    lift: 1158,
    land: 1188,
    met: true,
    word: { x: 2811, width: 40 },
    block: { x: 2150, y: 642, width: 716, height: 152 },
    label: { x: 2190, y: 652, width: 380, height: 33 },
    home: home(333),
    ink: { x: 2, y: 0.75 },
  },
  {
    id: "telehealth",
    lift: 1194,
    land: 1224,
    met: true,
    word: { x: 2811, width: 40 },
    block: { x: 2150, y: 808, width: 716, height: 118 },
    label: { x: 2190, y: 818, width: 380, height: 33 },
    home: home(394),
    ink: { x: 2, y: 0.75 },
  },
  {
    id: "scale",
    lift: 1230,
    land: 1260,
    met: true,
    word: { x: 2811, width: 40 },
    block: { x: 2150, y: 940, width: 716, height: 124 },
    label: { x: 2190, y: 950, width: 380, height: 33 },
    home: home(455),
    ink: { x: 2.25, y: 0.75 },
  },
];

/** Stops short of the window's rounded corner, which it would otherwise square off. */
const TABS: Box = { x: 2140, y: 0, width: 710, height: 96 };
/** Only as wide as its content, so the flap stays inside the panel as it swings forward. */
const HEADER: Box = { x: 2388, y: 180, width: 240, height: 204 };
const SUGGESTION: Box = { x: 2150, y: 100, width: 716, height: 136 };
const CHAT: Box = { x: 2150, y: 520, width: 716, height: 310 };

/** The text lines of both blocks on P08. "Suggestion: Exclude" locks on the f1302 chord. */
const LINES = [
  { y: 104, height: 42, start: 1288 },
  { y: 146, height: 41, start: 1291 },
  { y: 187, height: 45, start: 1294 },
  { y: 566, height: 84, start: 1290 },
  { y: 666, height: 40, start: 1292 },
  { y: 706, height: 40, start: 1294 },
  { y: 746, height: 40, start: 1295 },
  { y: 786, height: 40, start: 1296 },
] as const;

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

interface Pressed {
  readonly src: string;
  /** Exact button edges on the plate, measured; one px off leaves a sliver beside the crop. */
  readonly box: Box;
  readonly radius: number;
  readonly hover: HoverWindow;
  readonly click: number;
  /** Release ring-down. Must be over before anything else moves this piece. */
  readonly tau: number;
  /** Tint laid over the button: strength at full hover, and the extra flash on the click. */
  readonly tint: string;
  readonly hoverTint: number;
  readonly flash: number;
  readonly grow: number;
  readonly dip: number;
}

const ANALYZE: Pressed = {
  src: PLATE_FILES.p01,
  box: { x: 2402, y: 249, width: 212, height: 56 },
  radius: 18,
  // Back at rest on f1126, when the header it belongs to folds away.
  hover: { enter: 1104, arrive: 1112, leave: 1120, gone: FOLD_START },
  click: 1120,
  tau: 1.5,
  tint: "#FFFFFF",
  hoverTint: 0.16,
  flash: 0.12,
  grow: 0.035,
  dip: 0.085,
};

const CHIP: Pressed = {
  src: PLATE_FILES.p08,
  box: { x: 2227, y: 189, width: 88, height: 37 },
  radius: 9,
  hover: { enter: 1352, arrive: 1360, leave: 1376, gone: 1392 },
  click: 1368,
  tau: 4,
  tint: COLORS.blue,
  hoverTint: 0.14,
  flash: 0.16,
  grow: 0.07,
  dip: 0.15,
};

const BUTTON_SHADOW = "0 2px 4px rgba(13, 16, 22, 0.16), 0 8px 18px rgba(13, 16, 22, 0.22)";

/** A real button crop: it rises and tints under the pointer, then is pushed in by the click. */
const Pressable: FC<{ readonly frame: number; readonly button: Pressed }> = ({ frame, button }) => {
  const { src, box, radius, hover: window, click, tau, tint, hoverTint, flash, grow, dip } = button;
  if (frame <= window.enter || frame >= window.gone) return null; // the plate's own pixels
  const hover = hoverAt(frame, window);
  const press = pressAt(frame, click, tau, tau * 4);
  const scale = 1 + grow * hover - dip * press;
  const lit = hoverTint * hover + (frame >= click ? flash * (1 - ramp(frame, click, click + 6)) : 0);
  // Pushed flat against the panel, a button has no shadow left.
  const raised = Math.max(0, Math.min(1, hover - press));
  const pad = 4;
  const at = {
    position: "absolute",
    left: box.x - panel.x,
    top: box.y - panel.y,
    width: box.width,
    height: box.height,
    borderRadius: radius,
  } as const;

  return (
    <>
      <Cover
        box={{ x: box.x - pad, y: box.y - pad, width: box.width + 2 * pad, height: box.height + 2 * pad }}
        layer={LAYER.pressCover}
      />
      {/* One panel-sized plane, so its glyphs sample exactly like the plate's. The rounding is a
          2D child: Chrome ignores `round` in a clip-path on a layer this size. */}
      <Plane
        width={panel.width}
        height={panel.height}
        pose={{ x: panel.x, y: panel.y, z: layerZ(LAYER.press), scale }}
        transformOrigin={`${at.left + box.width / 2}px ${at.top + box.height / 2}px`}
      >
        <div style={{ ...at, boxShadow: BUTTON_SHADOW, opacity: raised }} />
        <div style={{ ...at, overflow: "hidden" }}>
          <Plane plateSrc={src} pose={{ x: -box.x, y: -box.y }} />
          <div style={{ position: "absolute", inset: 0, background: tint, opacity: lit }} />
        </div>
      </Plane>
    </>
  );
};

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
      const pop = popIn(frame, land - 4);
      if (frame < lift) return null; // still the plate's own pixels
      const leave = ramp(frame, lift, lift + 14);
      const lock = ramp(frame, land - 10, land - 2);
      return (
        <Fragment key={id}>
          <Cover box={row.block} />
          {leave < 1
            ? rowWithoutLabel(row).map((box) => (
                // Rolls up under its own top edge, like a row folding shut.
                <PanelCrop
                  key={`${box.x}-${box.y}`}
                  src={PLATE_FILES.p01}
                  box={{ ...box, y: box.y + box.height * leave, height: box.height * (1 - leave) }}
                  dy={-box.height * leave}
                />
              ))
            : null}
          {lock > 0 ? (
            <>
              {/* The chevron opens with the row; the dot and the verdict pop on the beat. */}
              <PanelCrop
                src={PLATE_FILES.p08}
                box={{ x: 2164, y: slot.y, width: 34 * lock, height: slot.height }}
                layer={LAYER.fresh}
              />
              {pop > 0 ? (
                <>
                  <PanelCrop
                    src={PLATE_FILES.p08}
                    box={{ x: 2200, y: slot.y + 3, width: 22, height: 22 }}
                    layer={LAYER.fresh}
                    scale={pop}
                  />
                  <PanelCrop
                    src={PLATE_FILES.p08}
                    box={{ x: row.word.x - 6, y: slot.y, width: row.word.width + 12, height: slot.height }}
                    layer={LAYER.fresh}
                    scale={lerp(0.55, 1, pop)}
                    opacity={ramp(frame, land - 4, land - 1)}
                  />
                </>
              ) : null}
            </>
          ) : null}
        </Fragment>
      );
    })}
  </>
);

/** One soft pill behind each verdict word, and one ring off its dot, as it lands. */
const VerdictGlow: FC<{ readonly frame: number; readonly row: VerdictRow }> = ({ frame, row }) => {
  const u = ramp(frame, row.land - 3, row.land + 25, (t) => 1 - (1 - t) ** 3);
  if (u <= 0 || u >= 1) return null;
  const { word, home: slot, met } = row;
  const color = met ? COLORS.greenLight : COLORS.redLight;
  const pill = { width: word.width + 28, height: 34 };
  const ring = 64;

  return (
    <>
      <Plane
        width={pill.width}
        height={pill.height}
        transformOrigin="50% 50%"
        pose={{
          x: word.x + word.width / 2 - pill.width / 2,
          y: slot.y + 15 - pill.height / 2,
          z: layerZ(LAYER.press),
          scale: lerp(0.7, 1.06, u),
        }}
        borderRadius={pill.height / 2}
        background={met ? APP_THEME.light.greenSoft : APP_THEME.light.redSoft}
        opacity={Math.min(1, u * 6) * (1 - u)}
      />
      <Plane
        width={ring}
        height={ring}
        transformOrigin="50% 50%"
        pose={{ x: 2211 - ring / 2, y: slot.y + 14 - ring / 2, z: layerZ(LAYER.press) }}
        opacity={0.8 * (1 - u)}
      >
        <svg width={ring} height={ring} style={{ display: "block" }}>
          <circle cx={ring / 2} cy={ring / 2} r={7 + 20 * u} fill="none" stroke={color} strokeWidth={3 - 2 * u} />
        </svg>
      </Plane>
    </>
  );
};

/** From f1270, over P08: the suggestion and the chat below it rise into their covered places. */
const SuggestionLayers: FC<{ readonly frame: number }> = ({ frame }) => (
  <>
    <Cover box={SUGGESTION} />
    <Cover box={CHAT} />
    {LINES.map(({ y, height, start }) => {
      // Each line rises out of its own baseline: position only, no fade.
      const u = ramp(frame, start, start + 14, glide);
      return u > 0 ? (
        <PanelCrop
          key={y}
          src={PLATE_FILES.p08}
          box={{ x: 2150, y, width: 716, height: height * u }}
          dy={height * (1 - u)}
        />
      ) : null;
    })}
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

      <Pressable frame={frame} button={ANALYZE} />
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
      {ROWS.map((row) => <VerdictGlow key={row.id} frame={frame} row={row} />)}
      <Pressable frame={frame} button={CHIP} />
    </>
  );
};
