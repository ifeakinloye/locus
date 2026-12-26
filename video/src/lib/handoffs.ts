/**
 * Shared exact join-frame state functions evaluated by adjacent beats so every
 * beat boundary (f300, f732, f1036, f1716, f2112, f2520) has < 0.5/255 pixel diff.
 */
import { flyTo, glide, lerp, ramp, smootherstep, track, type Key, type View } from "./motion";

// ---------------------------------------------------------------------------
// Join f300: Blue document morph (B1 Intro -> B2 Import)
// ---------------------------------------------------------------------------

export interface BlueDocState {
  readonly cx: number;
  readonly cy: number;
  readonly z: number;
  readonly width: number;
  readonly height: number;
  readonly radius: number;
  /** 0 = solid highlight block (no lines), 1 = icon/card-back document with 3 white lines. */
  readonly linesOpacity: number;
}

/**
 * Evaluates the exact geometry of the blue page / highlight block / card back across
 * f66..324. Both B1 (f0..300) and B2 (f300..324) call this same function, guaranteeing
 * zero velocity or pixel jump across f300.
 */
export function blueDocAt(frame: number): BlueDocState {
  // Icon page center at 300px icon at (690, 540):
  // icon top-left = (540, 390); doc rect in 1024 viewBox = (520, 268, 236, 290)
  // center = (540 + 638*300/1024, 390 + 413*300/1024) = (726.91, 511.00)
  // size = (69.14 x 84.96), rx = 42*300/1024 = 12.30
  const toBlock = ramp(frame, 66, 114, glide);
  const widen = ramp(frame, 186, 222, glide);
  const toCard = ramp(frame, 288, 324, glide);

  // Arc z out toward viewer on lift (66..114) and settle back to 0
  const liftArc = Math.sin(toBlock * Math.PI) * 180;

  // Base geometry from icon -> h1 block -> h2 widened block -> card back (300x392, r=24)
  const blockW = lerp(760, 880, widen);
  const blockH = 150;
  const blockR = 28;

  const w1 = lerp(69.14, blockW, toBlock);
  const h1 = lerp(84.96, blockH, toBlock);
  const r1 = lerp(12.3, blockR, toBlock);

  const cx1 = lerp(726.91, 960, toBlock);
  const cy1 = lerp(511.0, 612, toBlock);

  const width = lerp(w1, 300, toCard);
  const height = lerp(h1, 392, toCard);
  const radius = lerp(r1, 24, toCard);
  const cx = lerp(cx1, 960, toCard);
  const cy = lerp(cy1, 612, toCard);

  const linesOut = 1 - ramp(frame, 68, 92, smootherstep);
  const linesIn = ramp(frame, 296, 320, smootherstep);
  const linesOpacity = Math.min(1, Math.max(0, linesOut + linesIn));

  return {
    cx,
    cy,
    z: liftArc,
    width,
    height,
    radius,
    linesOpacity,
  };
}

// ---------------------------------------------------------------------------
// Joins f732, f1036, f1716: Shared 5-track AppWorld camera (B2 -> B3 -> B4 -> B5)
// ---------------------------------------------------------------------------

export interface AppCameraState {
  readonly x: number;
  readonly y: number; // world Y focused at screen center when using flyTo/scroll, or derived from TOP
  readonly z: number;
  readonly top: number;
  readonly rx: number;
  readonly ry: number;
}

const X_KEYS: readonly [Key, Key, ...Key[]] = [
  [732, 1332],
  [828, 1480],
  [936, 1480],
  [1020, 1560],
  [1104, 2508],
  [1368, 2508],
];

const Z_KEYS: readonly [Key, Key, ...Key[]] = [
  [732, 0.5],
  [828, 0.56],
  [936, 0.56],
  [1024, 0.5333],
  [1104, 0.8],
  [1132, 0.8],
  [1296, 1.3],
  [1368, 1.3],
];

const TOP_KEYS: readonly [Key, Key, ...Key[]] = [
  [732, 140],
  [828, 248],
  [936, 248],
  [1024, 190],
  [1368, 190],
];

const RX_KEYS: readonly [Key, Key, ...Key[]] = [
  [732, 0],
  [744, 0],
  [828, 8],
  [936, 7],
  [1024, 0],
  [1368, 0],
];

const RY_KEYS: readonly [Key, Key, ...Key[]] = [
  [732, 0],
  [744, 0],
  [828, 34],
  [936, 30],
  [1024, 0],
  [1368, 0],
];

/**
 * Exact continuous camera across B3 (732..1036), B4 (1036..1716), and the B5 pullback (1716..1764).
 * Uses `TOP`-locked tracks through f1368, then van Wijk & Nuij `flyTo` from panel to p.1 quote
 * (1368..1446), smooth scroll to p.2 (1520..1590), and pullback to loose sheet (1716..1764).
 */
export function appCameraAt(frame: number): AppCameraState {
  if (frame <= 1368) {
    const x = track(frame, X_KEYS);
    const z = track(frame, Z_KEYS);
    const top = track(frame, TOP_KEYS);
    const rx = track(frame, RX_KEYS);
    const ry = track(frame, RY_KEYS);
    // Convert TOP into equivalent world Y at screen center (540): top + y*z = 540 => y = (540 - top) / z
    const y = (540 - top) / z;
    return { x, y, z, top, rx, ry };
  }

  // At f1368: x = 2508, z = 1.30, top = 190 => world y at screen center = (540 - 190)/1.30 = 269.2308
  const fromPanel: View = { x: 2508, y: (540 - 190) / 1.3, zoom: 1.3 };
  const toQuote1: View = { x: 1230, y: 760, zoom: 1.8 };

  if (frame <= 1520) {
    const u = ramp(frame, 1368, 1446, glide);
    const v = flyTo(fromPanel, toQuote1, u, 1.1, 1920);
    return {
      x: v.x,
      y: v.y,
      z: v.zoom,
      top: 540 - v.y * v.zoom,
      rx: 0,
      ry: 0,
    };
  }

  if (frame <= 1716) {
    const uScroll = ramp(frame, 1520, 1590, glide);
    const y = lerp(760, 2610, uScroll);
    const z = 1.8;
    return {
      x: 1230,
      y,
      z,
      top: 540 - y * z,
      rx: 0,
      ry: 0,
    };
  }

  // Pullback into B5 loose page 2 sheet (f1716..1764):
  // Target: (1332, 2631.6, zoom 0.56) -> Page 2 top-left (692, 1828) lands at screen (601.6, 90.0)
  const uPull = ramp(frame, 1716, 1764, glide);
  const fromP2: View = { x: 1230, y: 2610, zoom: 1.8 };
  const toLoose: View = { x: 1332, y: 2631.6, zoom: 0.56 };
  const v = flyTo(fromP2, toLoose, uPull, 1.0, 1920);
  return {
    x: v.x,
    y: v.y,
    z: v.zoom,
    top: 540 - v.y * v.zoom,
    rx: 0,
    ry: 0,
  };
}

// ---------------------------------------------------------------------------
// Join f2112: Two AI cards state (B5 Judge -> B6 Your AI)
// ---------------------------------------------------------------------------

export interface TwoAiJoinState {
  readonly offsetX: number;
  readonly ryLeft: number;
  readonly ryRight: number;
  readonly groupRx: number;
  readonly centerY: number;
}

/** Exact Two-AI card pose at f2034..2112 so B5 and B6 match identically at f2112. */
export function twoAiAt(frame: number): TwoAiJoinState {
  const drift = Math.sin(ramp(frame, 2034, 2112, smootherstep) * Math.PI) * 1.5;
  return {
    offsetX: 425,
    ryLeft: 18 + drift,
    ryRight: -18 - drift,
    groupRx: 4,
    centerY: 560,
  };
}

// ---------------------------------------------------------------------------
// Join f2520: Dark workspace window (B6 Your AI -> B7 Export)
// ---------------------------------------------------------------------------

export const DARK_WINDOW_JOIN = {
  width: 1152,
  height: 720,
  zoom: 0.4,
  top: 350,
  centerX: 960,
  centerY: 350 + 360, // 710
} as const;
