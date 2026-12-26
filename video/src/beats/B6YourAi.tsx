/**
 * B6 · Your AI, your Mac · global f2112..2520.
 * The two AI cards turn over into a fan of provider cards, "Local" grows into the real model list,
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
  smoothstep,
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
// Playing-card fan
// ---------------------------------------------------------------------------

const PLAYING_CARD = { width: 236, height: 286, radius: 36 } as const;
/** The fan swings about a point below the frame; `apexY` is the Local card at rest. */
const FAN = { apexY: 620, radius: 1480, stackDrop: 40 } as const;
const PIVOT = { x: 960, y: FAN.apexY + FAN.radius } as const;
/** Box padding around a shape for its shadow. */
const BLEED = { x: 110, y: 160 } as const;
/** The AI cards are face down by here and become ordinary flat cards. */
const TURNED = 2140;

/** `delay` staggers the sweep from the center out; `exit` is the angle once Local is picked. */
const FAN_CARDS = {
  claude: { angle: -17, z: 0, delay: 8, exit: -34, label: "Claude" },
  codex: { angle: -8.5, z: 12, delay: 4, exit: -23, label: "Codex" },
  local: { angle: 0, z: 24, delay: 0, exit: 0, label: "Local" },
  antigravity: { angle: 8.5, z: 12.2, delay: 4, exit: 23, label: "Antigravity" },
  openrouter: { angle: 17, z: 0.2, delay: 8, exit: 34, label: "OpenRouter" },
} as const satisfies Record<ProviderId, { angle: number; z: number; delay: number; exit: number; label: string }>;

interface CardState {
  /** Screen position of the card center. */
  readonly x: number;
  readonly y: number;
  readonly z: number;
  readonly rx: number;
  readonly rz: number;
}

/**
 * A card's whole path: gathered into one stack, swept out into the fan, breathing while the
 * cursor travels, then (all but Local) opened wider and tucked away below the frame.
 */
function fanCardAt(frame: number, id: ProviderId): CardState {
  const card = FAN_CARDS[id];
  const picked = id !== "local";
  const sweep = ramp(frame, 2136 + card.delay, 2180 + card.delay, glide);
  // Starts before the sweep lands and is still moving at the click, so nothing ever parks.
  const breathe = ramp(frame, 2156, 2276, smoothstep);
  const open = picked ? ramp(frame, 2244, 2278, smootherstep) : 0;
  const tuck = picked ? ramp(frame, 2248, 2290, smootherstep) : 0;

  const spread = card.angle * sweep + (card.angle / 17) * 0.8 * breathe;
  const angle = lerp(spread, card.exit, open);
  const rad = (angle * Math.PI) / 180;
  const radius = FAN.radius - FAN.stackDrop * (1 - sweep);
  return {
    x: PIVOT.x + radius * Math.sin(rad),
    y: PIVOT.y - radius * Math.cos(rad) - 4 * breathe + 720 * tuck,
    // Siblings drop behind the growing Local card before it comes down to z 0.
    z: card.z - (picked ? 140 * ramp(frame, 2244, 2254) : 0),
    rx: 0,
    rz: angle,
  };
}

/** Claude and Local arrive from the AI cards; the other three wait in the stack. */
function cardAt(frame: number, id: ProviderId): CardState {
  const fan = fanCardAt(frame, id);
  if (id !== "claude" && id !== "local") return fan;

  const join = twoAiPoseAt(frame);
  const move = ramp(frame, 2112, 2150, smootherstep);
  // Local lifts over Claude while the two still-turning cards cross.
  const lift =
    id === "local"
      ? 100 * Math.sin(Math.PI * move)
      : 40 * Math.sin(Math.PI * ramp(frame, 2112, 2140, smootherstep));
  const startX = id === "claude" ? 960 - join.offsetX : 960 + join.offsetX;
  return {
    x: lerp(startX, fan.x, move),
    y: lerp(join.centerY, fan.y, move),
    z: lerp(0, fan.z, move) + lift,
    rx: lerp(join.rx, fan.rx, move),
    rz: fan.rz,
  };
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

const CardMark: FC<{ readonly id: ProviderId; readonly height: number; readonly opacity?: number }> = ({
  id,
  height,
  opacity = 1,
}) => (
  <div style={{ opacity }}>
    <div style={{ position: "absolute", left: -42, top: -66, width: 84, height: 84 }}>
      <ProviderGlyph id={id} size={84} />
    </div>
    <div
      style={{
        position: "absolute",
        left: -PLAYING_CARD.width / 2,
        width: PLAYING_CARD.width,
        top: height / 2 - 66,
        textAlign: "center",
        fontFamily: FONTS.ui,
        fontSize: 28,
        lineHeight: "34px",
        fontWeight: 500,
        color: COLORS.ink,
      }}
    >
      {FAN_CARDS[id].label}
    </div>
  </div>
);

/** The 1px edge that keeps overlapping white cards apart. */
const CardRim: FC<{
  readonly width: number;
  readonly height: number;
  readonly radius: number;
  readonly opacity?: number;
}> = ({ width, height, radius, opacity = 1 }) => (
  <div
    style={{
      position: "absolute",
      left: -width / 2,
      top: -height / 2,
      width,
      height,
      borderRadius: radius,
      border: "1px solid rgba(13, 16, 22, 0.10)",
      boxSizing: "border-box",
      opacity,
    }}
  />
);

const CardFace: FC<{
  readonly id: ProviderId;
  readonly width: number;
  readonly height: number;
  readonly radius: number;
}> = ({ id, width, height, radius }) => (
  <MorphRect width={width} height={height} radius={radius} fill={CARD_FILL}>
    <CardMark id={id} height={height} />
    <CardRim width={width} height={height} radius={radius} />
  </MorphRect>
);

// ---------------------------------------------------------------------------
// The two AI cards turn into provider cards (join f2112; faces shared with B5)
// ---------------------------------------------------------------------------

/** Claude and Local start as the AI cards and turn over on the way to the stack (f2112..2140). */
const TurningCard: FC<{ readonly frame: number; readonly id: "claude" | "local"; readonly side: AiSide }> = ({
  frame,
  id,
  side,
}) => {
  const join = twoAiPoseAt(frame);
  const state = cardAt(frame, id);
  const turn = ramp(frame, 2112, TURNED, smootherstep);
  const move = ramp(frame, 2112, 2150, smootherstep);
  const startRy = side === 1 ? join.ryLeft : join.ryRight;
  // The provider card is on the back, so the AI card ends half a turn round.
  const endRy = side === 1 ? 180 : -180;

  const width = lerp(TWO_AI_CARD.width, PLAYING_CARD.width, move);
  const height = lerp(TWO_AI_CARD.height, PLAYING_CARD.height, move);
  const radius = lerp(TWO_AI_CARD.radius, PLAYING_CARD.radius, move);
  // The face shrinks uniformly; it is edge-on before its shape matters.
  const fit = Math.min(width / TWO_AI_CARD.width, height / TWO_AI_CARD.height);

  return (
    <Group x={960} y={state.y} rx={state.rx}>
      <Node x={state.x - 960} y={0} z={state.z} ry={lerp(startRy, endRy, turn)}>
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
          width={width + BLEED.x}
          height={height + BLEED.y}
          hidden
        >
          <CardFace id={id} width={width} height={height} radius={radius} />
        </Leaf>
      </Node>
    </Group>
  );
};

/** A provider card lying flat in the stack or the fan. */
const FanCard: FC<{ readonly frame: number; readonly id: ProviderId }> = ({ frame, id }) => {
  const state = cardAt(frame, id);
  // The three that are not AI cards come up underneath the deck as it closes.
  const opacity = id === "claude" || id === "local" ? 1 : ramp(frame, 2140, 2152);
  return (
    <Group x={960} y={state.y} rx={state.rx}>
      <Leaf
        opacity={opacity}
        pose={{ x: state.x - 960, y: 0, z: state.z, rz: state.rz }}
        width={PLAYING_CARD.width + BLEED.x}
        height={PLAYING_CARD.height + BLEED.y}
      >
        <CardFace id={id} {...PLAYING_CARD} />
      </Leaf>
    </Group>
  );
};

/** Siblings of Local that need no turn. */
const STACKED = ["codex", "antigravity", "openrouter"] as const;

// ---------------------------------------------------------------------------
// Local card -> model list -> Settings -> app window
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
  readonly z: number;
  readonly rx: number;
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
    const from = cardAt(frame, "local");
    const width = lerp(PLAYING_CARD.width, CARD.width * CARD_ZOOM, grow);
    const scale = width / CARD.width;
    return {
      cx: lerp(from.x, CARD_CENTER.x, grow),
      cy: lerp(from.y, CARD_CENTER.y, grow),
      z: from.z * (1 - grow),
      rx: from.rx * (1 - grow),
      width,
      height: lerp(PLAYING_CARD.height, CARD.height * CARD_ZOOM, grow),
      radius: lerp(PLAYING_CARD.radius, RADIUS.card * CARD_ZOOM, grow),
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
    z: 0,
    rx: 0,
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
  const press =
    settle(frame - 2234, VIDEO.fps, SPRING_SNAPPY, 6) - settle(frame - 2242, VIDEO.fps, SPRING_SNAPPY, 14);
  const plates = ramp(frame, 2248, 2272);
  const workspace = ramp(frame, 2424, 2448);
  const { clip, scale, plateX, plateY } = shape;

  return (
    <Group x={shape.cx} y={shape.cy} rx={shape.rx}>
      <Leaf
        pose={{ x: 0, y: 0, z: shape.z, scale: 1 - 0.05 * press }}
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
          {frame < 2264 ? (
            <CardRim
              width={shape.width}
              height={shape.height}
              radius={shape.radius}
              opacity={1 - ramp(frame, 2244, 2264)}
            />
          ) : null}
        </MorphRect>
        <CardMark id="local" height={PLAYING_CARD.height} opacity={1 - ramp(frame, 2244, 2258)} />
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
  const turning = frame < TURNED;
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

      {/* The siblings are tucked below the frame by f2290. */}
      {frame < 2292 ? (
        <>
          {STACKED.map((id) => (
            <FanCard key={id} frame={frame} id={id} />
          ))}
          {/* f2140 swaps each turned card for a flat one on identical pixels. */}
          {turning ? <TurningCard frame={frame} id="claude" side={1} /> : <FanCard frame={frame} id="claude" />}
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
