/**
 * B6 · Your AI, your Mac · global f2112..2520.
 * The two AI cards turn over into provider tiles, "Local" grows into the real model list,
 * the camera pulls back to the whole app, and one edge turns paper into obsidian.
 */
import type { FC, ReactNode } from "react";

import { CanvasBackdrop } from "../components/CanvasBackdrop";
import { Cursor } from "../components/Cursor";
import { atDepth, FRAME_LAYER, Leaf, MorphRect, PlateImage } from "../components/ExportCard";
import { ProviderGlyph, type ProviderId } from "../components/ProviderTiles";
import {
  DIFFERS_STRIP,
  DiffersStripFace,
  TWO_AI_CARD,
  TWO_AI_SHADOW,
  TwoAiCardFace,
  twoAiPoseAt,
  type AiSide,
} from "../components/TwoAiCards";
import { DARK_WINDOW_JOIN } from "../lib/handoffs";
import {
  glide,
  interpolateCursor,
  lerp,
  poseTransform,
  ramp,
  settle,
  smootherstep,
  SPRING_SNAPPY,
  type CursorScript,
} from "../lib/motion";
import { PLATE_FILES, PLATE_SIZE, REGIONS, type Box } from "../lib/plates";
import { ZERO_BYTES_COPY } from "../lib/timeline";
import { APP_THEME, COLORS, FONTS } from "../lib/tokens";
import { VIDEO } from "../lib/video";
import { Plane } from "../three/Plane";

const CARD_FILL = APP_THEME.light.card;

// ---------------------------------------------------------------------------
// Arc
// ---------------------------------------------------------------------------

const ARC_RADIUS = 1500;
const ARC_CENTER = { x: 960, y: 600 } as const;
const ARC_TILT = 10;
const TILE = { size: 210, radius: 48 } as const;
/** Box padding around a shape for its shadow and the name under a tile. */
const BLEED = { x: 110, y: 160 } as const;

const ARC = {
  claude: { angle: -24, slot: -2, out: -84, label: "Claude" },
  codex: { angle: -12, slot: -1, out: -72, label: "Codex" },
  local: { angle: 0, slot: 0, out: 0, label: "Local" },
  antigravity: { angle: 12, slot: 1, out: 72, label: "Antigravity" },
  openrouter: { angle: 24, slot: 2, out: 84, label: "OpenRouter" },
} as const satisfies Record<ProviderId, { angle: number; slot: number; out: number; label: string }>;

/** `translateZ(-R) rotateY(a) translateZ(R)` written out as a position. */
function onArc(angle: number): { readonly x: number; readonly z: number } {
  const rad = (angle * Math.PI) / 180;
  return { x: ARC_RADIUS * Math.sin(rad), z: ARC_RADIUS * (Math.cos(rad) - 1) };
}

const arcLift = (slot: number): number => -16 * Math.abs(slot) ** 1.6;

/** Angle of a tile: at rest on the arc, then thrown outward while Local grows. */
function angleAt(frame: number, id: ProviderId): number {
  return lerp(ARC[id].angle, ARC[id].out, ramp(frame, 2244, 2290, smootherstep));
}

const Group: FC<{ readonly x: number; readonly y: number; readonly rx: number; readonly children: ReactNode }> = ({
  x,
  y,
  rx,
  children,
}) => (
  <div
    style={{
      position: "absolute",
      left: 0,
      top: 0,
      width: 0,
      height: 0,
      transformStyle: "preserve-3d",
      transformOrigin: "0 0",
      transform: poseTransform({ x, y, rx }),
    }}
  >
    {children}
  </div>
);

/** A zero-size 3D carrier. It draws nothing itself: faces go in a `Leaf` or `Plane`. */
const Node: FC<{
  readonly x: number;
  readonly y: number;
  readonly z?: number;
  readonly ry?: number;
  readonly children: ReactNode;
}> = ({ x, y, z = 0, ry = 0, children }) => (
  <div
    style={{
      position: "absolute",
      left: 0,
      top: 0,
      width: 0,
      height: 0,
      transformStyle: "preserve-3d",
      transformOrigin: "0 0",
      transform: poseTransform({ x, y, z, ry }),
    }}
  >
    {children}
  </div>
);

const TileMark: FC<{ readonly id: ProviderId; readonly height: number; readonly opacity?: number }> = ({
  id,
  height,
  opacity = 1,
}) => (
  <div style={{ opacity }}>
    <div style={{ position: "absolute", left: -44, top: -44, width: 88, height: 88 }}>
      <ProviderGlyph id={id} size={88} />
    </div>
    <div
      style={{
        position: "absolute",
        left: -150,
        width: 300,
        top: height / 2 + 18,
        textAlign: "center",
        fontFamily: FONTS.ui,
        fontSize: 28,
        lineHeight: "34px",
        fontWeight: 500,
        color: COLORS.ink,
      }}
    >
      {ARC[id].label}
    </div>
  </div>
);

const TileFace: FC<{ readonly id: ProviderId }> = ({ id }) => (
  <>
    <MorphRect width={TILE.size} height={TILE.size} radius={TILE.radius} fill={CARD_FILL} />
    <TileMark id={id} height={TILE.size} />
  </>
);

// ---------------------------------------------------------------------------
// The two AI cards turn into tiles (join f2112; faces shared with B5)
// ---------------------------------------------------------------------------

/** Claude and Local start as the AI cards and turn over into tiles (f2112..2164). */
const TurningCard: FC<{ readonly frame: number; readonly id: "claude" | "local"; readonly side: AiSide }> = ({
  frame,
  id,
  side,
}) => {
  const join = twoAiPoseAt(frame);
  const turn = ramp(frame, 2112, 2160, smootherstep);
  const move = ramp(frame, 2112, 2164, smootherstep);
  const arc = onArc(ARC[id].angle);
  const startX = side === 1 ? -join.offsetX : join.offsetX;
  const startRy = side === 1 ? join.ryLeft : join.ryRight;
  // The tile is on the back of the card, so the card ends half a turn past the arc angle.
  const endRy = ARC[id].angle + (side === 1 ? 180 : -180);

  // The face shrinks uniformly; it is edge-on before its shape matters.
  const fit = Math.min(
    lerp(TWO_AI_CARD.width, TILE.size, move) / TWO_AI_CARD.width,
    lerp(TWO_AI_CARD.height, TILE.size, move) / TWO_AI_CARD.height,
  );

  return (
    <Group x={960} y={lerp(join.centerY, ARC_CENTER.y, move)} rx={lerp(join.rx, ARC_TILT, move)}>
      <Node
        x={lerp(startX, arc.x, move)}
        y={lerp(0, arcLift(ARC[id].slot), move)}
        z={lerp(0, arc.z, move) + Math.sin(turn * Math.PI) * 90}
        ry={lerp(startRy, endRy, turn)}
      >
        <Plane
          width={TWO_AI_CARD.width}
          height={TWO_AI_CARD.height}
          pose={{ x: -TWO_AI_CARD.width / 2, y: -TWO_AI_CARD.height / 2, scale: fit }}
          transformOrigin="50% 50%"
          borderRadius={TWO_AI_CARD.radius}
          boxShadow={TWO_AI_SHADOW}
          backfaceHidden
        >
          <TwoAiCardFace side={side} />
        </Plane>
        <Leaf
          pose={{ x: 0, y: 0, z: -0.5, ry: 180 }}
          width={lerp(TWO_AI_CARD.width, TILE.size, move) + BLEED.x}
          height={lerp(TWO_AI_CARD.height, TILE.size, move) + BLEED.y}
          hidden
        >
            <MorphRect
              width={lerp(TWO_AI_CARD.width, TILE.size, move)}
              height={lerp(TWO_AI_CARD.height, TILE.size, move)}
              radius={lerp(TWO_AI_CARD.radius, TILE.radius, move)}
              fill={CARD_FILL}
            />
            <TileMark id={id} height={lerp(TWO_AI_CARD.height, TILE.size, move)} />
        </Leaf>
      </Node>
    </Group>
  );
};

/** A tile resting on the arc. `rise` (0..1) rolls it up from below the frame. */
const ArcTile: FC<{ readonly frame: number; readonly id: ProviderId; readonly rise?: number }> = ({
  frame,
  id,
  rise = 1,
}) => {
  const angle = angleAt(frame, id);
  const { x, z } = onArc(angle);
  return (
    <Group x={ARC_CENTER.x} y={ARC_CENTER.y} rx={ARC_TILT}>
      <Leaf
        pose={{ x, y: arcLift(ARC[id].slot) + (1 - rise) * 660, z, rx: -50 * (1 - rise), ry: angle }}
        width={TILE.size + BLEED.x}
        height={TILE.size + BLEED.y}
      >
        <TileFace id={id} />
      </Leaf>
    </Group>
  );
};

const RISING = [
  { id: "codex", start: 2116 },
  { id: "antigravity", start: 2124 },
  { id: "openrouter", start: 2132 },
] as const;

// ---------------------------------------------------------------------------
// Local tile -> model list -> Settings -> app window
// ---------------------------------------------------------------------------

const CARD_ZOOM = 1.15;
const CARD = REGIONS.localModelCard;
const WINDOW: Box = { x: 0, y: 0, width: PLATE_SIZE.width, height: PLATE_SIZE.height };
/** Corner radii in plate pixels: card, Settings dialog, app window. */
const RADIUS = { card: 24, dialog: 32, window: 18 / DARK_WINDOW_JOIN.zoom } as const;
const CARD_CENTER = { x: 960, y: 620 } as const;

const lerpBox = (a: Box, b: Box, u: number): Box => ({
  x: lerp(a.x, b.x, u),
  y: lerp(a.y, b.y, u),
  width: lerp(a.width, b.width, u),
  height: lerp(a.height, b.height, u),
});

interface ModelShape {
  readonly cx: number;
  readonly cy: number;
  readonly width: number;
  readonly height: number;
  readonly radius: number;
  /** Plate scale and the plate's top-left relative to (cx, cy). */
  readonly scale: number;
  readonly plateX: number;
  readonly plateY: number;
  /** Visible region in plate pixels. */
  readonly clip: Box;
  readonly clipRadius: number;
}

function modelShapeAt(frame: number): ModelShape {
  const grow = ramp(frame, 2244, 2292, glide);
  const pull = ramp(frame, 2376, 2432, smootherstep);

  if (frame < 2376) {
    const width = lerp(TILE.size, CARD.width * CARD_ZOOM, grow);
    const scale = width / CARD.width;
    return {
      cx: CARD_CENTER.x,
      cy: lerp(ARC_CENTER.y, CARD_CENTER.y, grow),
      width,
      height: lerp(TILE.size, CARD.height * CARD_ZOOM, grow),
      radius: lerp(TILE.radius, RADIUS.card * CARD_ZOOM, grow),
      scale,
      plateX: -(CARD.x + CARD.width / 2) * scale,
      plateY: -(CARD.y + CARD.height / 2) * scale,
      clip: CARD,
      clipRadius: RADIUS.card,
    };
  }

  // One zoom about a fixed screen point, from the card to the window of the f2520 join.
  const zoom = CARD_ZOOM * (DARK_WINDOW_JOIN.zoom / CARD_ZOOM) ** pull;
  const along = (CARD_ZOOM - zoom) / (CARD_ZOOM - DARK_WINDOW_JOIN.zoom);
  const fromX = CARD_CENTER.x - (CARD.x + CARD.width / 2) * CARD_ZOOM;
  const fromY = CARD_CENTER.y - (CARD.y + CARD.height / 2) * CARD_ZOOM;
  const originX = lerp(fromX, DARK_WINDOW_JOIN.centerX - DARK_WINDOW_JOIN.width / 2, along);
  const originY = lerp(fromY, DARK_WINDOW_JOIN.top, along);

  const toDialog = ramp(frame, 2376, 2408, smootherstep);
  const toWindow = ramp(frame, 2398, 2434, smootherstep);
  const clip = lerpBox(lerpBox(CARD, REGIONS.settingsDialog, toDialog), WINDOW, toWindow);
  const clipRadius = lerp(lerp(RADIUS.card, RADIUS.dialog, toDialog), RADIUS.window, toWindow);

  const width = clip.width * zoom;
  const height = clip.height * zoom;
  const cx = originX + clip.x * zoom + width / 2;
  const cy = originY + clip.y * zoom + height / 2;

  return {
    cx,
    cy,
    width,
    height,
    radius: clipRadius * zoom,
    scale: zoom,
    plateX: originX - cx,
    plateY: originY - cy,
    clip,
    clipRadius,
  };
}

/** A soft bar that steps down the four local models, 12 frames apart. */
const ModelHighlight: FC<{ readonly frame: number; readonly shape: ModelShape }> = ({ frame, shape }) => {
  const opacity = ramp(frame, 2292, 2300) * (1 - ramp(frame, 2340, 2356));
  const row =
    ramp(frame, 2300, 2308, smootherstep) +
    ramp(frame, 2312, 2320, smootherstep) +
    ramp(frame, 2324, 2332, smootherstep);
  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: 1176,
        height: 66,
        borderRadius: 14,
        background: "rgba(37, 99, 235, 0.10)",
        transformOrigin: "0 0",
        transform: poseTransform({
          x: shape.plateX + 1048 * shape.scale,
          y: shape.plateY + (602 + row * 72) * shape.scale,
          scale: shape.scale,
        }),
        opacity,
      }}
    />
  );
};

const ModelWindow: FC<{ readonly frame: number }> = ({ frame }) => {
  const shape = modelShapeAt(frame);
  const grow = ramp(frame, 2244, 2292, glide);
  const press =
    settle(frame - 2234, VIDEO.fps, SPRING_SNAPPY, 6) - settle(frame - 2242, VIDEO.fps, SPRING_SNAPPY, 14);
  const plates = ramp(frame, 2248, 2272);
  const workspace = ramp(frame, 2424, 2448);
  const { clip, scale, plateX, plateY } = shape;

  return (
    <Group x={shape.cx} y={shape.cy} rx={ARC_TILT * (1 - grow)}>
      <Leaf
        pose={{ x: 0, y: 0, scale: 1 - 0.05 * press }}
        width={shape.width + BLEED.x}
        height={shape.height + BLEED.y}
      >
        <MorphRect width={shape.width} height={shape.height} radius={shape.radius} fill={CARD_FILL}>
          {/* The visible plate region, rounded like the card, dialog or window it shows. */}
          <div
            style={{
              position: "absolute",
              left: 0,
              top: 0,
              width: clip.width * scale,
              height: clip.height * scale,
              borderRadius: shape.clipRadius * scale,
              overflow: "hidden",
              transformOrigin: "0 0",
              transform: poseTransform({ x: plateX + clip.x * scale, y: plateY + clip.y * scale }),
              opacity: plates,
            }}
          >
            {/* Covered by the light workspace once it is fully in. */}
            {workspace < 1 ? (
              <PlateImage src={PLATE_FILES.p13} x={-clip.x * scale} y={-clip.y * scale} scale={scale} />
            ) : null}
            <PlateImage
              src={PLATE_FILES.p19Light}
              x={-clip.x * scale}
              y={-clip.y * scale}
              scale={scale}
              opacity={workspace}
            />
          </div>
          <ModelHighlight frame={frame} shape={shape} />
        </MorphRect>
        <TileMark id="local" height={TILE.size} opacity={1 - ramp(frame, 2244, 2258)} />
      </Leaf>
    </Group>
  );
};

/** The dark workspace at the f2520 join, drawn centred on (960, 710). */
const DarkJoinWindow: FC = () => (
  <Leaf
    pose={{ x: DARK_WINDOW_JOIN.centerX, y: DARK_WINDOW_JOIN.centerY }}
    width={DARK_WINDOW_JOIN.width + BLEED.x}
    height={DARK_WINDOW_JOIN.height + BLEED.y}
  >
    <MorphRect
      width={DARK_WINDOW_JOIN.width}
      height={DARK_WINDOW_JOIN.height}
      radius={RADIUS.window * DARK_WINDOW_JOIN.zoom}
      fill={APP_THEME.dark.window}
    >
      <PlateImage
        src={PLATE_FILES.p19Dark}
        x={-DARK_WINDOW_JOIN.width / 2}
        y={-DARK_WINDOW_JOIN.height / 2}
        scale={DARK_WINDOW_JOIN.zoom}
      />
    </MorphRect>
  </Leaf>
);

// ---------------------------------------------------------------------------
// Beat
// ---------------------------------------------------------------------------

/** Enters from below the frame, presses Local at f2240, then leaves downward. */
const CURSOR: CursorScript = {
  start: { x: 1500, y: 1180 },
  actions: [
    { kind: "move", startFrame: 2176, durationInFrames: 52, to: { x: 1008, y: 654 } },
    { kind: "click", frame: 2240 },
    { kind: "move", startFrame: 2252, durationInFrames: 40, to: { x: 1260, y: 1200 } },
  ],
};

export const B6YourAi: FC<{ readonly frame: number }> = ({ frame }) => {
  const turning = frame < 2164;
  const drop = ramp(frame, 2112, 2146, smootherstep);
  const join = twoAiPoseAt(frame);
  const wipeX =
    -60 + 2040 * ramp(frame, ZERO_BYTES_COPY.wipeStart, ZERO_BYTES_COPY.wipeEnd, smootherstep);
  const darkEdge = Math.max(0, Math.min(1920, wipeX));

  return (
    <>
      {/* "Differs" leaves through the bottom edge before it unmounts. */}
      {frame < 2148 ? (
        <Group x={960} y={join.centerY} rx={join.rx}>
          <Plane
            width={DIFFERS_STRIP.width}
            height={DIFFERS_STRIP.height}
            pose={{ x: -DIFFERS_STRIP.width / 2, y: join.stripY - DIFFERS_STRIP.height / 2 + drop * 520, z: 60 }}
            transformOrigin="50% 50%"
            borderRadius={DIFFERS_STRIP.radius}
            boxShadow={TWO_AI_SHADOW}
            backfaceHidden
          >
            <DiffersStripFace />
          </Plane>
        </Group>
      ) : null}

      {/* Rising tiles start below the frame; thrown tiles end past its sides (f2292). */}
      {frame < 2292 ? (
        <>
          {RISING.map(({ id, start }) => (
            <ArcTile key={id} frame={frame} id={id} rise={ramp(frame, start, start + 32, glide)} />
          ))}
          {/* f2164 swaps each turned card for a flat tile on identical pixels. */}
          {turning ? (
            <TurningCard frame={frame} id="claude" side={1} />
          ) : (
            <ArcTile frame={frame} id="claude" />
          )}
        </>
      ) : null}

      {turning ? <TurningCard frame={frame} id="local" side={2} /> : <ModelWindow frame={frame} />}

      {/* Off screen at both ends. */}
      {frame >= 2176 && frame < 2294 ? (
        <div style={{ ...FRAME_LAYER, transform: atDepth(60) }}>
          <Cursor state={interpolateCursor(frame, VIDEO.fps, CURSOR)} size={46} />
        </div>
      ) : null}

      {/* One edge turns canvas and window dark together; zero width until f2448. */}
      {darkEdge > 0 ? (
        <div
          style={{
            ...FRAME_LAYER,
            transform: atDepth(1),
            clipPath: `inset(0 ${(1920 - darkEdge).toFixed(2)}px 0 0)`,
          }}
        >
          <CanvasBackdrop appearance="dark" />
          <DarkJoinWindow />
        </div>
      ) : null}
    </>
  );
};
