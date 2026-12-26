/**
 * B7 · Export, tuck in, end · global f2520..2880 · Signature D.
 * The dark window deals out the export files, becomes the icon's tile, the papers slide in
 * behind the L, and the front one turns back into the blue page.
 */
import type { FC, ReactNode } from "react";
import { Img, staticFile } from "remotion";

import {
  DarkCanvas,
  EXPORT_CARD,
  EXPORT_CARD_FILL,
  ExportCardFace,
  Leaf,
  MorphRect,
  PAGE_ASPECT,
  PaperPage,
  PlateImage,
  type ExportKind,
  type PaperId,
} from "../components/ExportCard";
import { IconLSvg, IconPageSvg, IconTileSvg } from "../components/IconLayers";
import { pressAt } from "../components/Cursor";
import { DARK_WINDOW_JOIN } from "../lib/handoffs";
import { glide, lerp, poseTransform, ramp, smootherstep, smoothstep, type Pose } from "../lib/motion";
import { PLATE_FILES, PLATE_SIZE, REGIONS } from "../lib/plates";
import { APP_THEME, COLORS, FONTS } from "../lib/tokens";

// ---------------------------------------------------------------------------
// Icon geometry
// ---------------------------------------------------------------------------

const ICON = { size: 560, x: 960, y: 640 } as const;
const UNIT = ICON.size / 1024;

/** The blue page slot (520, 268, 236×290 in the 1024 viewBox) at 560 px. */
const SLOT = {
  width: 236 * UNIT,
  radius: 42 * UNIT,
  x: ICON.x + (638 - 512) * UNIT,
  y: ICON.y + (413 - 512) * UNIT,
} as const;

/** The squircle tile is 824 of 1024 units; 450 keeps the shrunk window inside it. */
const WINDOW_END = { size: 450, radius: 110 } as const;

/** Room around a shape for its shadow. */
const BLEED = 120;
/** Box for a 560 px icon layer and its shadow. */
const ICON_BOX = ICON.size + BLEED;

/** A zero-size 3D group. It draws nothing itself: faces go in a `Leaf`. */
const Group: FC<{ readonly pose: Pose; readonly children: ReactNode }> = ({ pose, children }) => (
  <div
    style={{
      position: "absolute",
      left: 0,
      top: 0,
      width: 0,
      height: 0,
      transformStyle: "preserve-3d",
      transformOrigin: "0 0",
      transform: poseTransform(pose),
    }}
  >
    {children}
  </div>
);

/** A 560 px icon layer centred on the parent's origin. */
const IconLayer: FC<{ readonly children: ReactNode }> = ({ children }) => (
  <div
    style={{
      position: "absolute",
      left: -ICON.size / 2,
      top: -ICON.size / 2,
      width: ICON.size,
      height: ICON.size,
    }}
  >
    {children}
  </div>
);

// ---------------------------------------------------------------------------
// The dark window: recedes for the export (f2520), then becomes the tile (f2640)
// ---------------------------------------------------------------------------

/** Odd length: edge-on falls between two frames, so the turning window never blinks out. */
const TUMBLE = { start: 2645, end: 2686 } as const;

/** The window's journey into the icon: it tumbles backward and lands as the squircle tile. */
const Window: FC<{ readonly frame: number }> = ({ frame }) => {
  const shrink = ramp(frame, 2640, 2688, smootherstep);
  const back = ramp(frame, 2520, 2572, glide) * (1 - shrink);
  const flip = ramp(frame, TUMBLE.start, TUMBLE.end, smootherstep);
  const front = flip < 0.5;
  // Both faces share one width, so the edge that swaps them is continuous.
  const width = lerp(DARK_WINDOW_JOIN.width, WINDOW_END.size, shrink);
  const pose = {
    x: ICON.x,
    y: lerp(DARK_WINDOW_JOIN.centerY, ICON.y, shrink),
    // Pushed back while it turns, so its swinging edge stays behind the fan of papers.
    z: 0.02 - 700 * back - 260 * Math.sin(Math.PI * flip),
    rx: front ? 180 * flip : 180 * (flip - 1),
  };

  if (!front) {
    return (
      <Leaf pose={{ ...pose, scale: width / WINDOW_END.size }} width={ICON_BOX} height={ICON_BOX}>
        <IconLayer>
          <IconTileSvg size={ICON.size} idPrefix="b7t" />
        </IconLayer>
      </Leaf>
    );
  }
  const scale = width / PLATE_SIZE.width;
  const height = PLATE_SIZE.height * scale;
  return (
    <Leaf pose={pose} width={width + BLEED} height={height + BLEED}>
      <MorphRect
        width={width}
        height={height}
        radius={lerp(18, 60, shrink)}
        fill={APP_THEME.dark.window}
        shadow={1 - ramp(frame, 2640, 2660)}
      >
        <PlateImage
          src={PLATE_FILES.p19Dark}
          x={(-PLATE_SIZE.width * scale) / 2}
          y={(-PLATE_SIZE.height * scale) / 2}
          scale={scale}
        />
        {/* Dimmed, not see-through: PRISMA has to be able to disappear behind it. */}
        <div
          style={{
            position: "absolute",
            left: -width / 2 - 1,
            top: -height / 2 - 1,
            width: width + 2,
            height: height + 2,
            background: COLORS.obsidian,
            opacity: 0.65 * ramp(frame, 2520, 2572, glide),
          }}
        />
      </MorphRect>
    </Leaf>
  );
};

// ---------------------------------------------------------------------------
// Export cards and the four papers they become
// ---------------------------------------------------------------------------

const GROUP = { x: 960, y: 620, rx: 6 } as const;
/** Fan height above the icon tile, relative to the group. */
const FAN_Y = 330 - GROUP.y;
const PAPER_FAN_WIDTH = REGIONS.page1.width * 0.2;
const FRONT_SLOT = 2;

interface FileCard {
  readonly kind: ExportKind;
  readonly paper: PaperId;
  /** Order dealt out of the window: PRISMA is 0, then the inner pair, then the outer. */
  readonly deal: number;
  /** Position in the four-paper fan. */
  readonly slot: number;
  readonly x: number;
  readonly y: number;
  readonly rz: number;
  readonly z: number;
  /** Depth in the fan; the front paper is highest. */
  readonly fanZ: number;
}

const FILE_CARDS: readonly FileCard[] = [
  { kind: "decisions", paper: "mendez", deal: 2, slot: 0, x: -640, y: 40, rz: -9, z: 20, fanZ: 10 },
  { kind: "evidence", paper: "bauer", deal: 1, slot: 1, x: -420, y: 0, rz: -4, z: 60, fanZ: 11 },
  { kind: "covidence", paper: "lindholm", deal: 1, slot: FRONT_SLOT, x: 420, y: 0, rz: 4, z: 60, fanZ: 13 },
  { kind: "protocol", paper: "kowalski", deal: 2, slot: 3, x: 640, y: 40, rz: 9, z: 20, fanZ: 12 },
];

const PRISMA_SCALE = 0.6;

/** Cards leave the window from the center out, 5 frames apart, each on a long glide. */
const dealStart = (order: number): number => 2520 + order * 5;
const dealt = (frame: number, order: number): number =>
  ramp(frame, dealStart(order), dealStart(order) + 68, glide);

/**
 * The whole deck stands up out of the window as one, f2520..2554. At 88° (plus the group's 6°)
 * it is edge-on to the camera, so it needs no fade to arrive. Every card shares this turn:
 * the planes stay parallel, and the files stay hidden behind PRISMA until they slide out.
 */
function standAt(frame: number): { readonly rx: number; readonly z: number } {
  const rx = 88 * (1 - ramp(frame, 2520, 2554, glide));
  // Lifts the deck's low edge clear of the window.
  const half = (REGIONS.prismaDialog.height * PRISMA_SCALE * lerp(0.3, 1, dealt(frame, 0))) / 2;
  return { rx, z: half * Math.sin((rx * Math.PI) / 180) };
}

/**
 * The fan's weightless float: rises, opens and comes forward. It starts under the deal and is
 * still moving at f2640, so the gather picks it up mid-motion and absorbs it by f2680.
 */
const HOVER = { rise: 10, open: 1.2, forward: 14 } as const;
const hoverAt = (frame: number): number => ramp(frame, 2552, 2668, smoothstep);
/** Largest card tilt in the export fan; that card opens by the full `HOVER.open`. */
const OUTER_RZ = 9;

interface PaperState {
  readonly pose: Pose;
  readonly width: number;
  readonly height: number;
  readonly radius: number;
}

/** File to paper. Odd length, like every flip here, so no frame is exactly edge-on. */
const TURN = { start: 2640, end: 2667 } as const;
const isPaper = (frame: number): boolean => ramp(frame, TURN.start, TURN.end, smootherstep) >= 0.5;

/**
 * The export card turning over to the paper on its back. Left cards turn one way, right cards
 * the other, so each inner edge swings behind. The inner pair rises further: two parallel cards
 * would otherwise trade places in depth while they still overlap.
 */
function turnAt(frame: number, card: FileCard): { readonly ry: number; readonly lift: number } {
  const flip = ramp(frame, TURN.start, TURN.end, smootherstep);
  const dir = card.slot < 1.5 ? 1 : -1;
  const inner = card.slot === 1 || card.slot === 2;
  return {
    ry: dir * 180 * (flip < 0.5 ? flip : flip - 1),
    lift: (inner ? 340 : 50) * Math.sin(Math.PI * flip),
  };
}

/** One card's whole journey: dealt out, gathered into the fan, slid into the pocket. */
function fileCardAt(frame: number, card: FileCard): PaperState {
  const u = dealt(frame, card.deal);
  const { rx, z } = standAt(frame);
  const { ry, lift } = turnAt(frame, card);
  const hover = hoverAt(frame);
  const gather = ramp(frame, 2640, 2680, smootherstep);
  const slide = ramp(frame, 2676, 2712, smootherstep);
  const converge = ramp(frame, 2712, 2720);

  const fanX = (card.slot - 1.5) * 120;
  const slotX = SLOT.x - GROUP.x + (card.slot - FRONT_SLOT) * 6 * (1 - converge);
  const slotY = SLOT.y - GROUP.y;

  const paperWidth = PAPER_FAN_WIDTH * (SLOT.width / PAPER_FAN_WIDTH) ** slide;
  const width = lerp(EXPORT_CARD.width, paperWidth, gather);

  return {
    pose: {
      x: lerp(lerp(card.x * u, fanX, gather), slotX, slide),
      y: lerp(lerp(lerp(90, card.y, u) - HOVER.rise * hover, FAN_Y, gather), slotY, slide),
      z:
        lerp(lerp(lerp(1, card.z, u) + HOVER.forward * hover, card.fanZ, gather), 0.04 + card.slot * 0.001, converge) +
        z +
        lift,
      rx,
      ry,
      rz: lerp(lerp(card.rz * (u + (HOVER.open / OUTER_RZ) * hover), (card.slot - 1.5) * 9, gather), 0, slide),
      scale: lerp(0.3, 1, u),
    },
    width,
    height: lerp(EXPORT_CARD.height, paperWidth * PAGE_ASPECT, gather),
    radius: lerp(lerp(EXPORT_CARD.radius, 16, gather), SLOT.radius, slide),
  };
}

/** The face of a card: the export file, then the paper printed on its back. */
const CardFace: FC<{ readonly frame: number; readonly card: FileCard; readonly state: PaperState }> = ({
  frame,
  card,
  state,
}) => {
  const { width, height, radius } = state;
  const paper = isPaper(frame);
  // The face loses the light as it turns away from it.
  const dim = 0.22 * Math.sin(Math.PI * ramp(frame, TURN.start, TURN.end, smootherstep));

  return (
    <MorphRect
      width={width}
      height={height}
      radius={radius}
      fill={paper ? COLORS.white : EXPORT_CARD_FILL}
      // Casts nothing while it is still stacked behind PRISMA.
      shadow={ramp(frame, dealStart(card.deal), dealStart(card.deal) + 20) * (1 - ramp(frame, 2708, 2720))}
      drop={10}
    >
      {paper ? (
        <PaperPage paper={card.paper} width={width} />
      ) : (
        <div
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            transformOrigin: "0 0",
            transform: poseTransform({
              x: 0,
              y: 0,
              scale: Math.min(width / EXPORT_CARD.width, height / EXPORT_CARD.height),
            }),
          }}
        >
          <ExportCardFace kind={card.kind} />
        </div>
      )}
      {dim > 0 ? (
        <div
          style={{
            position: "absolute",
            left: -width / 2 - 1,
            top: -height / 2 - 1,
            width: width + 2,
            height: height + 2,
            background: COLORS.obsidian,
            opacity: dim,
          }}
        />
      ) : null}
    </MorphRect>
  );
};

const FileCardPlane: FC<{ readonly frame: number; readonly card: FileCard }> = ({ frame, card }) => {
  if (frame <= dealStart(card.deal)) return null;
  const state = fileCardAt(frame, card);
  // Under the blue page from f2712, so they can leave before the icon swap.
  const covered = card.slot === FRONT_SLOT ? 1 : 1 - ramp(frame, 2712, 2720);

  return (
    <Leaf
      pose={state.pose}
      width={state.width + BLEED}
      height={state.height + BLEED}
      opacity={covered}
    >
      <CardFace frame={frame} card={card} state={state} />
    </Leaf>
  );
};

/** Room around the blue page for its own drop shadow. */
const PAGE_BLEED = 45;

/**
 * The icon's blue page, `width` px wide and centred on the origin. Cropped to the page so
 * the rest of the 560 px SVG never widens the plane it is drawn on.
 */
const BluePage: FC<{ readonly width: number }> = ({ width }) => {
  const k = width / SLOT.width;
  const halfW = width / 2 + PAGE_BLEED;
  const halfH = (width * PAGE_ASPECT) / 2 + PAGE_BLEED;
  // Page centre inside the 560 px SVG.
  const center = { x: 638 * UNIT, y: 413 * UNIT };
  return (
    <div
      style={{
        position: "absolute",
        left: -halfW,
        top: -halfH,
        width: halfW * 2,
        height: halfH * 2,
        overflow: "hidden",
      }}
    >
      <div
        style={{
          position: "absolute",
          left: halfW - center.x,
          top: halfH - center.y,
          width: ICON.size,
          height: ICON.size,
          transformOrigin: `${center.x}px ${center.y}px`,
          transform: poseTransform({ x: 0, y: 0, scale: k }),
        }}
      >
        <IconPageSvg size={ICON.size} idPrefix="b7p" />
      </div>
    </div>
  );
};

/** The Lindholm paper turns over (f2696..2720) and its back is the icon's blue page. */
const FrontPaper: FC<{ readonly frame: number; readonly card: FileCard }> = ({ frame, card }) => {
  if (frame <= dealStart(card.deal)) return null;
  const state = fileCardAt(frame, card);
  const flip = ramp(frame, 2695, 2720, smootherstep);
  // Lift while turning so the swinging edge never cuts through the tile or the other papers.
  const lift = Math.sin(flip * Math.PI) * 90;

  return (
    <Group pose={{ ...state.pose, z: (state.pose.z ?? 0) + lift, ry: (state.pose.ry ?? 0) + 180 * flip }}>
      {/* Front white paper visible for ry in [0, 90°]; swaps at exact edge-on (zero width) so Chrome never Z-fights! */}
      {flip <= 0.5 ? (
        <Leaf
          pose={{ x: 0, y: 0, z: 1.0 }}
          width={state.width + BLEED}
          height={state.height + BLEED}
        >
          <CardFace frame={frame} card={card} state={state} />
        </Leaf>
      ) : null}
      {/* Blue page back face visible for ry in (90°, 180°]. */}
      {flip > 0.5 ? (
        <Leaf
          pose={{ x: 0, y: 0, z: -1.0, ry: 180 }}
          width={state.width + BLEED}
          height={state.height + BLEED}
          hidden
        >
          <BluePage width={state.width} />
        </Leaf>
      ) : null}
    </Group>
  );
};

// ---------------------------------------------------------------------------
// PRISMA dialog (the app's own counts)
// ---------------------------------------------------------------------------

/** "Copy summary" in P18 plate pixels, measured. */
const COPY_BUTTON = { x: 1639, y: 1195, width: 220, height: 56, radius: 18 } as const;
const COPY_HIT = 2592;
const LABEL_INSET = 18;

/** The button is pressed on the beat, light crosses it, and it reads "Copied", as in the app. */
const CopyButton: FC<{ readonly frame: number }> = ({ frame }) => {
  if (frame < COPY_HIT - 5) return null; // the plate's own button
  const press = pressAt(frame, COPY_HIT, 5, 14);
  const turn = ramp(frame, COPY_HIT, COPY_HIT + 16, glide);
  const sweep = ramp(frame, COPY_HIT + 2, COPY_HIT + 30);
  const ring = ramp(frame, COPY_HIT, COPY_HIT + 24, (u) => 1 - (1 - u) ** 3);
  const { width, height, radius } = COPY_BUTTON;
  return (
    <>
      {/* The plate's own button, painted out: this one shrinks when pressed. */}
      <div
        style={{
          position: "absolute",
          left: COPY_BUTTON.x - 3,
          top: COPY_BUTTON.y - 3,
          width: width + 6,
          height: height + 6,
          background: APP_THEME.light.window,
        }}
      />
      <div
        style={{
          position: "absolute",
          left: 0,
          top: 0,
          width,
          height,
          transformOrigin: "50% 50%",
          transform: poseTransform({ x: COPY_BUTTON.x, y: COPY_BUTTON.y, scale: 1 - 0.09 * press }),
        }}
      >
        {ring > 0 && ring < 1 ? (
          <div
            style={{
              position: "absolute",
              inset: -4 - 22 * ring,
              borderRadius: radius + 4 + 22 * ring,
              border: `${(7 - 5 * ring).toFixed(3)}px solid ${COLORS.blueBright}`,
              opacity: 1 - ring,
            }}
          />
        ) : null}
        <div style={{ position: "absolute", inset: 0, borderRadius: radius, overflow: "hidden", background: "#0A0A0B" }}>
          <div style={{ transform: poseTransform({ x: 0, y: -height * turn }) }}>
            {/* The plate's label only: its corners are not black. */}
            <div
              style={{
                position: "relative",
                left: LABEL_INSET,
                width: width - 2 * LABEL_INSET,
                height,
                overflow: "hidden",
              }}
            >
              <PlateImage src={PLATE_FILES.p18Clean} x={-COPY_BUTTON.x - LABEL_INSET} y={-COPY_BUTTON.y} scale={1} />
            </div>
            <div
              style={{
                width,
                height,
                lineHeight: `${height}px`,
                textAlign: "center",
                fontFamily: FONTS.ui,
                fontSize: 26,
                fontWeight: 500,
                color: COLORS.white,
              }}
            >
              Copied
            </div>
          </div>
          {sweep > 0 && sweep < 1 ? (
            <div
              style={{
                position: "absolute",
                left: 0,
                top: 0,
                width: 90,
                height,
                background: "linear-gradient(90deg, rgba(255,255,255,0), rgba(255,255,255,0.34), rgba(255,255,255,0))",
                transform: `translate3d(${(-120 + 360 * sweep).toFixed(3)}px, 0px, 0px) skewX(-20deg)`,
              }}
            />
          ) : null}
        </div>
      </div>
    </>
  );
};

/** First frame PRISMA is wholly hidden by the closed fan of papers. */
const TUCKED = 2680;
/** Behind the four papers and narrower than their closed fan. */
const TUCK = { scale: 0.3, z: -60 } as const;

const PrismaCard: FC<{ readonly frame: number }> = ({ frame }) => {
  const box = REGIONS.prismaDialog;
  const width = box.width * PRISMA_SCALE;
  const height = box.height * PRISMA_SCALE;
  const radius = 32 * PRISMA_SCALE;
  if (frame <= dealStart(0)) return null;
  const u = dealt(frame, 0);
  const { rx, z } = standAt(frame);
  const hover = hoverAt(frame);
  // Shrinks and falls back first, so it is behind the papers before they close over it.
  const tuck = ramp(frame, 2640, 2664, smootherstep);

  return (
    <Leaf
      pose={{
        x: 0,
        y: lerp(lerp(90, 0, u) - HOVER.rise * hover, FAN_Y - 12, tuck),
        z: lerp(lerp(1, 160, u) + HOVER.forward * hover, TUCK.z, tuck) + z,
        rx,
        scale: lerp(0.3, 1, u) * TUCK.scale ** tuck,
      }}
      width={width + BLEED}
      height={height + BLEED}
    >
      <MorphRect width={width} height={height} radius={radius} fill={APP_THEME.light.window} drop={10}>
        <div
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            transformOrigin: "0 0",
            transform: poseTransform({
              x: -width / 2 - box.x * PRISMA_SCALE,
              y: -height / 2 - box.y * PRISMA_SCALE,
              scale: PRISMA_SCALE,
            }),
          }}
        >
          <PlateImage src={PLATE_FILES.p18Clean} x={0} y={0} scale={1} />
          <CopyButton frame={frame} />
        </div>
      </MorphRect>
    </Leaf>
  );
};

// ---------------------------------------------------------------------------
// End card
// ---------------------------------------------------------------------------

const Line: FC<{
  readonly frame: number;
  readonly order: number;
  readonly centerY: number;
  readonly height: number;
  readonly children: ReactNode;
}> = ({ frame, order, centerY, height, children }) => {
  const u = ramp(frame, 2728 + order * 4, 2748 + order * 4, glide);
  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: 1920,
        height,
        display: "flex",
        justifyContent: "center",
        alignItems: "center",
        lineHeight: `${height}px`,
        whiteSpace: "nowrap",
        transform: poseTransform({ x: 0, y: centerY - height / 2 + (1 - u) * 22 }),
        opacity: u,
      }}
    >
      {children}
    </div>
  );
};

const EndCopy: FC<{ readonly frame: number }> = ({ frame }) => {
  const sheen = ramp(frame, 2772, 2812);
  return (
    <>
      <Line frame={frame} order={0} centerY={470} height={176}>
        <span
          style={{
            fontFamily: FONTS.display,
            fontSize: 148,
            fontWeight: 600,
            letterSpacing: "-0.03em",
            color: COLORS.bone,
          }}
        >
          Locus
        </span>
      </Line>
      <Line frame={frame} order={1} centerY={596} height={56}>
        <span style={{ fontFamily: FONTS.ui, fontSize: 44, fontWeight: 500, letterSpacing: "-0.02em", color: COLORS.bone }}>
          Full-text screening for systematic reviews
        </span>
      </Line>
      <Line frame={frame} order={2} centerY={662} height={40}>
        <span style={{ fontFamily: FONTS.ui, fontSize: 30, fontWeight: 500, color: COLORS.boneSoft }}>
          Open source (MIT)
        </span>
      </Line>
      <Line frame={frame} order={3} centerY={772} height={76}>
        <span
          style={{
            position: "relative",
            overflow: "hidden",
            display: "flex",
            alignItems: "center",
            gap: 16,
            height: 76,
            padding: "0 36px 0 40px",
            borderRadius: 38,
            background: COLORS.blue,
            color: COLORS.white,
            fontFamily: FONTS.ui,
            fontSize: 34,
            fontWeight: 600,
            letterSpacing: "-0.01em",
          }}
        >
          {/* One pass of light once the button has settled. */}
          {sheen > 0 && sheen < 1 ? (
            <span
              style={{
                position: "absolute",
                left: 0,
                top: 0,
                width: 150,
                height: 76,
                background: "linear-gradient(90deg, rgba(255,255,255,0), rgba(255,255,255,0.30), rgba(255,255,255,0))",
                transform: `translate3d(${(-200 + 940 * sheen).toFixed(3)}px, 0px, 0px) skewX(-20deg)`,
              }}
            />
          ) : null}
          github.com/ifeakinloye/locus
          <svg width={28} height={28} viewBox="0 0 24 24" fill="none" stroke={COLORS.white} strokeWidth={2.6}>
            <path d="M6 18 18 6M8 6h10v10" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </span>
      </Line>
      <Line frame={frame} order={4} centerY={884} height={38}>
        <span
          style={{
            display: "flex",
            gap: 48,
            fontFamily: FONTS.ui,
            fontSize: 28,
            fontWeight: 500,
            color: COLORS.boneSoft,
          }}
        >
          <span>macOS Apple Silicon</span>
          <span>Windows preview</span>
        </span>
      </Line>
    </>
  );
};

// ---------------------------------------------------------------------------
// Beat
// ---------------------------------------------------------------------------

/** The separate planes are flat by f2720; the whole icon replaces them on the next frame. */
const ICON_SWAP = 2721;

export const B7Export: FC<{ readonly frame: number }> = ({ frame }) => {
  const layered = frame < ICON_SWAP;
  const rise = ramp(frame, 2656, 2684, glide);
  const flatten = ramp(frame, 2708, 2720, smootherstep);
  const settleIn = ramp(frame, 2720, 2756, glide);
  /** The blue page clicks home: the whole icon gives a little and springs back. */
  const seat = 1 - 0.035 * Math.sin(Math.min(1, Math.max(0, (frame - 2720) / 9)) * Math.PI);

  return (
    <>
      <DarkCanvas />

      {layered ? <Window frame={frame} /> : null}

      {layered ? (
        <>
          <Group pose={{ x: GROUP.x, y: GROUP.y, rx: GROUP.rx * (1 - ramp(frame, 2640, 2680, smootherstep)) }}>
            {FILE_CARDS.map((card) =>
              card.slot === FRONT_SLOT ? (
                <FrontPaper key={card.kind} frame={frame} card={card} />
              ) : (
                <FileCardPlane key={card.kind} frame={frame} card={card} />
              ),
            )}
            {/* The closed fan covers it completely from f2676. */}
            {frame < TUCKED ? <PrismaCard frame={frame} /> : null}
          </Group>

          {/* The L starts below the frame and settles in front of the papers. */}
          {frame >= 2656 ? (
            <Leaf
              pose={{
                x: ICON.x,
                y: ICON.y + (1 - rise) * 700,
                z: lerp(lerp(200, 40, rise), 0.06, flatten),
              }}
              width={ICON_BOX}
              height={ICON_BOX}
            >
              <IconLayer>
                <IconLSvg size={ICON.size} idPrefix="b7l" />
              </IconLayer>
            </Leaf>
          ) : null}
        </>
      ) : (
        <Leaf
          pose={{
            x: ICON.x,
            y: lerp(ICON.y, 286, settleIn),
            scale: lerp(1, 176 / ICON.size, settleIn) * seat,
          }}
          width={ICON_BOX}
          height={ICON_BOX}
        >
          <IconLayer>
            <Img src={staticFile(PLATE_FILES.locusIcon)} style={{ width: ICON.size, height: ICON.size }} />
          </IconLayer>
        </Leaf>
      )}

      {/* Mounts at zero opacity; every line is at rest from f2764. */}
      {frame >= 2728 ? <EndCopy frame={frame} /> : null}
    </>
  );
};
