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

const Window: FC<{ readonly frame: number }> = ({ frame }) => {
  const back = ramp(frame, 2520, 2572, glide) * (1 - ramp(frame, 2640, 2688, smootherstep));
  const shrink = ramp(frame, 2640, 2688, smootherstep);
  const width = lerp(DARK_WINDOW_JOIN.width, WINDOW_END.size, shrink);
  const height = lerp(DARK_WINDOW_JOIN.height, WINDOW_END.size, shrink);
  const scale = Math.max(width / PLATE_SIZE.width, height / PLATE_SIZE.height);

  return (
    <Leaf
      pose={{ x: ICON.x, y: lerp(DARK_WINDOW_JOIN.centerY, ICON.y, shrink), z: -700 * back }}
      width={width + BLEED}
      height={height + BLEED}
      opacity={1 - 0.65 * back}
    >
        <MorphRect
          width={width}
          height={height}
          radius={lerp(18, WINDOW_END.radius, shrink)}
          fill={APP_THEME.dark.window}
          shadow={1 - ramp(frame, 2660, 2688)}
        >
          <PlateImage
            src={PLATE_FILES.p19Dark}
            x={(-PLATE_SIZE.width * scale) / 2}
            y={(-PLATE_SIZE.height * scale) / 2}
            scale={scale}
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

/** Cards leave the window from the center out, 5 frames apart, each on a long glide. */
function dealt(frame: number, order: number): { readonly u: number; readonly opacity: number } {
  const start = 2520 + order * 5;
  return { u: ramp(frame, start, start + 68, glide), opacity: ramp(frame, start, start + 8) };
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

/** One card's whole journey: dealt out, gathered into the fan, slid into the pocket. */
function fileCardAt(frame: number, card: FileCard): PaperState {
  const { u } = dealt(frame, card.deal);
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
      z: lerp(lerp(lerp(1, card.z, u) + HOVER.forward * hover, card.fanZ, gather), 0.04 + card.slot * 0.001, converge),
      rz: lerp(lerp(card.rz * (u + (HOVER.open / OUTER_RZ) * hover), (card.slot - 1.5) * 9, gather), 0, slide),
      scale: lerp(0.3, 1, u),
    },
    width,
    height: lerp(EXPORT_CARD.height, paperWidth * PAGE_ASPECT, gather),
    radius: lerp(lerp(EXPORT_CARD.radius, 16, gather), SLOT.radius, slide),
  };
}

/** The face of a card: the export file, cross-fading into a real paper page. */
const CardFace: FC<{ readonly frame: number; readonly card: FileCard; readonly state: PaperState }> = ({
  frame,
  card,
  state,
}) => {
  const fileOpacity = 1 - ramp(frame, 2646, 2664);
  const pageOpacity = ramp(frame, 2650, 2672);
  const { width, height, radius } = state;

  return (
    <MorphRect
      width={width}
      height={height}
      radius={radius}
      fill={pageOpacity < 1 ? EXPORT_CARD_FILL : COLORS.white}
      shadow={1 - ramp(frame, 2708, 2720)}
      drop={10}
    >
      {fileOpacity > 0 ? (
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
            opacity: fileOpacity,
          }}
        >
          <ExportCardFace kind={card.kind} />
        </div>
      ) : null}
      {pageOpacity > 0 ? <PaperPage paper={card.paper} width={width} opacity={pageOpacity} /> : null}
    </MorphRect>
  );
};

const FileCardPlane: FC<{ readonly frame: number; readonly card: FileCard }> = ({ frame, card }) => {
  const state = fileCardAt(frame, card);
  const { opacity } = dealt(frame, card.deal);
  // Under the blue page from f2712, so they can leave before the icon swap.
  const covered = card.slot === FRONT_SLOT ? 1 : 1 - ramp(frame, 2712, 2720);

  return (
    <Leaf
      pose={state.pose}
      width={state.width + BLEED}
      height={state.height + BLEED}
      opacity={opacity * covered}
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
  const state = fileCardAt(frame, card);
  const { opacity } = dealt(frame, card.deal);
  const flip = ramp(frame, 2696, 2720, smootherstep);
  // Lift while turning so the swinging edge never cuts through the tile or the other papers.
  const lift = Math.sin(flip * Math.PI) * 90;

  return (
    <Group pose={{ ...state.pose, z: (state.pose.z ?? 0) + lift, ry: 180 * flip }}>
      {/* Front white paper visible for ry in [0, 90°]; swaps at exact edge-on (zero width) so Chrome never Z-fights! */}
      {flip <= 0.5 ? (
        <Leaf
          pose={{ x: 0, y: 0, z: 1.0 }}
          width={state.width + BLEED}
          height={state.height + BLEED}
          opacity={opacity}
          hidden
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

const PRISMA_SCALE = 0.6;
/** "Copy summary" in P18 plate pixels. */
const COPY_BUTTON = { x: 1638, y: 1195, width: 220, height: 56 } as const;

const PrismaCard: FC<{ readonly frame: number }> = ({ frame }) => {
  const { u, opacity } = dealt(frame, 0);
  const hover = hoverAt(frame);
  const gather = ramp(frame, 2640, 2680, smootherstep);
  const box = REGIONS.prismaDialog;
  const width = box.width * PRISMA_SCALE;
  const height = box.height * PRISMA_SCALE;
  const radius = 32 * PRISMA_SCALE;
  const highlight = ramp(frame, 2592, 2602);

  return (
    // Fades as the four files turn into papers.
    <Leaf
      pose={{
        x: 0,
        y: lerp(lerp(90, 0, u) - HOVER.rise * hover, FAN_Y, gather),
        z: lerp(1, 160, u) + HOVER.forward * hover * (1 - gather),
        scale: lerp(0.3, 1, u) * lerp(1, 0.3, gather),
      }}
      width={width + BLEED}
      height={height + BLEED}
      opacity={opacity * (1 - ramp(frame, 2648, 2670))}
    >
        <MorphRect width={width} height={height} radius={radius} fill={APP_THEME.light.window} drop={10}>
          <PlateImage
            src={PLATE_FILES.p18Clean}
            x={-width / 2 - box.x * PRISMA_SCALE}
            y={-height / 2 - box.y * PRISMA_SCALE}
            scale={PRISMA_SCALE}
          />
          <div
            style={{
              position: "absolute",
              left: -width / 2 + (COPY_BUTTON.x - box.x) * PRISMA_SCALE - 6,
              top: -height / 2 + (COPY_BUTTON.y - box.y) * PRISMA_SCALE - 6,
              width: COPY_BUTTON.width * PRISMA_SCALE + 12,
              height: COPY_BUTTON.height * PRISMA_SCALE + 12,
              borderRadius: 14,
              border: `3px solid ${COLORS.blue}`,
              boxSizing: "border-box",
              opacity: highlight,
            }}
          />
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

const EndCopy: FC<{ readonly frame: number }> = ({ frame }) => (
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

// ---------------------------------------------------------------------------
// Beat
// ---------------------------------------------------------------------------

/** The separate planes are flat by f2720; the whole icon replaces them on the next frame. */
const ICON_SWAP = 2721;

export const B7Export: FC<{ readonly frame: number }> = ({ frame }) => {
  const layered = frame < ICON_SWAP;
  const tileIn = ramp(frame, 2668, 2688);
  const rise = ramp(frame, 2656, 2684, glide);
  const flatten = ramp(frame, 2708, 2720, smootherstep);
  const settleIn = ramp(frame, 2720, 2756, glide);

  return (
    <>
      <DarkCanvas />

      {/* Fully covered by the tile from f2688. */}
      {frame < 2692 ? <Window frame={frame} /> : null}

      {layered ? (
        <>
          {tileIn > 0 ? (
            <Leaf pose={{ x: ICON.x, y: ICON.y, z: 0.02 }} width={ICON_BOX} height={ICON_BOX} opacity={tileIn}>
              <IconLayer>
                <IconTileSvg size={ICON.size} idPrefix="b7t" />
              </IconLayer>
            </Leaf>
          ) : null}

          <Group pose={{ x: GROUP.x, y: GROUP.y, rx: GROUP.rx * (1 - ramp(frame, 2640, 2680, smootherstep)) }}>
            {FILE_CARDS.map((card) =>
              card.slot === FRONT_SLOT ? (
                <FrontPaper key={card.kind} frame={frame} card={card} />
              ) : (
                <FileCardPlane key={card.kind} frame={frame} card={card} />
              ),
            )}
            {frame < 2672 ? <PrismaCard frame={frame} /> : null}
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
            scale: lerp(1, 176 / ICON.size, settleIn),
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
