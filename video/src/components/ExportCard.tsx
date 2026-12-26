/**
 * Card primitives for B6 and B7: a morphing rounded rectangle (card, tile, app window,
 * paper), its shadow, a plate image, the four export file faces and a real paper page.
 * Everything draws centred on its parent's origin.
 */
import type { FC, ReactNode } from "react";
import { Img, staticFile } from "remotion";

import { poseTransform, type Pose } from "../lib/motion";
import { PLATE_FILES, PLATE_SIZE, REGIONS } from "../lib/plates";
import { APP_THEME, COLORS, FONTS } from "../lib/tokens";
import { CanvasBackdrop } from "./CanvasBackdrop";

const STAGE_PERSPECTIVE = 2400;

/**
 * A full-frame flat layer moved to depth `z` and rescaled, so it projects onto exactly the
 * same screen pixels. Use with `FRAME_LAYER`.
 */
export const atDepth = (z: number): string =>
  poseTransform({ x: 0, y: 0, z, scale: (STAGE_PERSPECTIVE - z) / STAGE_PERSPECTIVE });

export const FRAME_LAYER = {
  position: "absolute",
  left: 0,
  top: 0,
  width: 1920,
  height: 1080,
  transformOrigin: "960px 540px",
  pointerEvents: "none",
} as const;

/** Obsidian canvas pushed far back so planes can recede in front of it. */
export const DarkCanvas: FC = () => (
  <div style={{ ...FRAME_LAYER, transform: atDepth(-2000) }}>
    <CanvasBackdrop appearance="dark" />
  </div>
);

/**
 * Layout box for a morphing size: an even whole number just outside the shape, so its centre
 * stays on a whole pixel. The exact edge comes from `clip-path`, which is float precise.
 * Kept tight because oversized planes intersect their neighbours in 3D.
 */
const boxFor = (size: number): number => 2 * Math.ceil(size / 2) + 2;

/**
 * A drawn 3D plane: a real layout box centred on the pose, with children positioned from that
 * centre. Never draw from a zero-size element: when Chrome splits crossing planes it drops
 * whatever lies above or left of the element's own box.
 */
export const Leaf: FC<{
  readonly pose: Pose;
  /** Must cover everything drawn, shadows included. */
  readonly width: number;
  readonly height: number;
  readonly hidden?: boolean;
  readonly opacity?: number;
  readonly children: ReactNode;
}> = ({ pose, width, height, hidden = false, opacity = 1, children }) => {
  const boxWidth = boxFor(width);
  const boxHeight = boxFor(height);
  return (
    <div
      style={{
        position: "absolute",
        left: -boxWidth / 2,
        top: -boxHeight / 2,
        width: boxWidth,
        height: boxHeight,
        transformOrigin: "50% 50%",
        transform: poseTransform(pose),
        backfaceVisibility: hidden ? "hidden" : "visible",
        WebkitBackfaceVisibility: hidden ? "hidden" : "visible",
        opacity,
      }}
    >
      <div style={{ position: "absolute", left: boxWidth / 2, top: boxHeight / 2 }}>{children}</div>
    </div>
  );
};

const SHADOW_STEPS = 14;

/**
 * Soft shadow built from stacked SVG rects: no filter, and sub-pixel exact while the
 * rectangle morphs.
 */
export const SoftShadow: FC<{
  readonly width: number;
  readonly height: number;
  readonly radius: number;
  readonly opacity?: number;
  readonly spread?: number;
  readonly drop?: number;
}> = ({ width, height, radius, opacity = 1, spread = 3, drop = 16 }) => (
  <svg width={1} height={1} style={{ position: "absolute", left: 0, top: 0, overflow: "visible", opacity }}>
    {Array.from({ length: SHADOW_STEPS }, (_, i) => {
      const grow = (i - 3) * spread;
      return (
        <rect
          key={i}
          x={-width / 2 - grow}
          y={-height / 2 - grow + drop}
          width={Math.max(0, width + grow * 2)}
          height={Math.max(0, height + grow * 2)}
          rx={Math.max(0, radius + grow)}
          fill="#0A0C12"
          fillOpacity={0.011}
        />
      );
    })}
  </svg>
);

/**
 * A rounded rectangle of any size centred on the origin. Children are positioned relative
 * to that centre and clipped to the shape.
 */
export const MorphRect: FC<{
  readonly width: number;
  readonly height: number;
  readonly radius: number;
  readonly fill: string;
  readonly shadow?: number;
  readonly drop?: number;
  readonly children?: ReactNode;
}> = ({ width, height, radius, fill, shadow = 1, drop = 16, children }) => {
  const box = { width: boxFor(width), height: boxFor(height) };
  return (
    <>
      {shadow > 0 ? (
        <SoftShadow width={width} height={height} radius={radius} opacity={shadow} drop={drop} />
      ) : null}
      <div
        style={{
          position: "absolute",
          left: -box.width / 2,
          top: -box.height / 2,
          width: box.width,
          height: box.height,
          background: fill,
          clipPath: `inset(${(box.height - height) / 2}px ${(box.width - width) / 2}px round ${radius}px)`,
        }}
      >
        <div style={{ position: "absolute", left: box.width / 2, top: box.height / 2 }}>{children}</div>
      </div>
    </>
  );
};

/** A whole 2880×1800 plate with its top-left at (x, y), scaled about that corner. */
export const PlateImage: FC<{
  readonly src: string;
  readonly x: number;
  readonly y: number;
  readonly scale: number;
  readonly opacity?: number;
}> = ({ src, x, y, scale, opacity = 1 }) => (
  <Img
    src={staticFile(src)}
    style={{
      position: "absolute",
      left: 0,
      top: 0,
      width: PLATE_SIZE.width,
      height: PLATE_SIZE.height,
      maxWidth: "none",
      transformOrigin: "0 0",
      transform: poseTransform({ x, y, scale }),
      opacity,
    }}
  />
);

// ---------------------------------------------------------------------------
// Export file cards (320×430). Synthetic demo papers only.
// ---------------------------------------------------------------------------

export const EXPORT_CARD = { width: 320, height: 430, radius: 24 } as const;
export const EXPORT_CARD_FILL = APP_THEME.light.window;

export type ExportKind = "decisions" | "evidence" | "covidence" | "protocol";

const { text: INK, textMuted: MUTED, red: RED, green: GREEN, hairline: HAIRLINE } = APP_THEME.light;

const fileName = {
  fontFamily: FONTS.mono,
  fontSize: 26,
  lineHeight: "34px",
  fontWeight: 600,
  letterSpacing: "-0.02em",
  color: INK,
} as const;

const line = {
  fontFamily: FONTS.ui,
  fontSize: 26,
  lineHeight: "32px",
  fontWeight: 500,
  color: MUTED,
  whiteSpace: "nowrap",
} as const;

const rule = { height: 2, background: HAIRLINE, margin: "14px 0 6px" } as const;

const DECISIONS = [
  { paper: "Lindholm", decision: "Exclude", reason: "age" },
  { paper: "Mendez", decision: "Include", reason: null },
  { paper: "Bauer", decision: "Exclude", reason: "RCT" },
  { paper: "Kowalski", decision: "Include", reason: null },
] as const;

const EVIDENCE = [
  { criterion: "Ages 12–17", page: 1, quote: "aged 18 to 64" },
  { criterion: "Ages 12–17", page: 1, quote: "aged 14 to 24" },
  { criterion: "RCT", page: 1, quote: "is ongoing" },
  { criterion: "Ages 12–17", page: 1, quote: "aged 12 to 17" },
] as const;

const CRITERIA = ["Ages 12–17", "RCT", "Video CBT", "Anxiety scale"] as const;

const DecisionsFace: FC = () => (
  <>
    <div style={fileName}>decisions.csv</div>
    <div style={rule} />
    {DECISIONS.map((row) => (
      <div key={row.paper} style={{ marginTop: 14 }}>
        <div style={{ ...line, color: INK, fontWeight: 600 }}>{row.paper}</div>
        <div style={{ ...line, display: "flex", gap: 10 }}>
          <span style={{ color: row.decision === "Exclude" ? RED : GREEN }}>{row.decision}</span>
          {row.reason === null ? null : <span>{row.reason}</span>}
        </div>
      </div>
    ))}
  </>
);

const EvidenceFace: FC = () => (
  <>
    <div style={fileName}>evidence.csv</div>
    <div style={rule} />
    {EVIDENCE.map((row) => (
      <div key={row.quote} style={{ marginTop: 14 }}>
        <div style={{ ...line, display: "flex", gap: 10 }}>
          <span>{row.criterion}</span>
          <span>{`p. ${row.page}`}</span>
        </div>
        <div style={{ ...line, color: INK }}>{`“${row.quote}”`}</div>
      </div>
    ))}
  </>
);

const CovidenceFace: FC = () => (
  <div style={{ textAlign: "right" }}>
    <div style={{ ...line, color: INK, fontWeight: 600, fontSize: 28 }}>Covidence note</div>
    <div style={rule} />
    <div style={{ ...line, marginTop: 14 }}>Lindholm 2024</div>
    <div style={{ ...line, color: RED, fontWeight: 600, fontSize: 44, lineHeight: "60px", marginTop: 8 }}>
      Exclude
    </div>
    <div style={{ ...line, color: INK, marginTop: 12, lineHeight: "36px" }}>
      Enrolled adults
      <br />
      aged 18 to 64.
      <br />
      No one under 18
      <br />
      took part.
    </div>
  </div>
);

const ProtocolFace: FC = () => (
  <div style={{ textAlign: "right" }}>
    <div style={fileName}>protocol.md</div>
    <div style={fileName}>criteria.json</div>
    <div style={rule} />
    {CRITERIA.map((name) => (
      <div key={name} style={{ ...line, marginTop: 24 }}>
        {name}
      </div>
    ))}
  </div>
);

const FACES: Record<ExportKind, FC> = {
  decisions: DecisionsFace,
  evidence: EvidenceFace,
  covidence: CovidenceFace,
  protocol: ProtocolFace,
};

/** The printed face of one export card, centred on the origin. */
export const ExportCardFace: FC<{ readonly kind: ExportKind }> = ({ kind }) => {
  const Face = FACES[kind];
  return (
    <div
      style={{
        position: "absolute",
        left: -EXPORT_CARD.width / 2,
        top: -EXPORT_CARD.height / 2,
        width: EXPORT_CARD.width,
        height: EXPORT_CARD.height,
        padding: "26px 22px",
        boxSizing: "border-box",
      }}
    >
      <Face />
    </div>
  );
};

// ---------------------------------------------------------------------------
// Real paper pages
// ---------------------------------------------------------------------------

export type PaperId = "lindholm" | "mendez" | "bauer" | "kowalski";

const PAPERS: Record<PaperId, { readonly src: string; readonly pageOnly: boolean }> = {
  lindholm: { src: PLATE_FILES.page1Base, pageOnly: true },
  mendez: { src: PLATE_FILES.p03, pageOnly: false },
  bauer: { src: PLATE_FILES.p04, pageOnly: false },
  kowalski: { src: PLATE_FILES.p05, pageOnly: false },
};

/** Height over width of a page card: the same 236×290 ratio as the icon's blue page. */
export const PAGE_ASPECT = 290 / 236;

/** Page 1 of a paper, `width` px wide and centred on the origin. */
export const PaperPage: FC<{ readonly paper: PaperId; readonly width: number; readonly opacity?: number }> = ({
  paper,
  width,
  opacity = 1,
}) => {
  const { src, pageOnly } = PAPERS[paper];
  const { page1 } = REGIONS;
  const scale = width / page1.width;
  const height = width * PAGE_ASPECT;
  return (
    <div style={{ opacity }}>
      <Img
        src={staticFile(src)}
        style={{
          position: "absolute",
          left: 0,
          top: 0,
          width: pageOnly ? page1.width : PLATE_SIZE.width,
          height: pageOnly ? page1.height : PLATE_SIZE.height,
          maxWidth: "none",
          transformOrigin: "0 0",
          transform: poseTransform({
            x: -width / 2 - (pageOnly ? 0 : page1.x * scale),
            y: -height / 2 - (pageOnly ? 0 : page1.y * scale),
            scale,
          }),
        }}
      />
      {/* Blank paper over the app's "Not screened" pill at the foot of P03 to P05. */}
      <div
        style={{
          position: "absolute",
          left: -width / 2,
          top: -height / 2 + 1500 * scale,
          width,
          height: height - 1500 * scale,
          background: COLORS.white,
        }}
      />
    </div>
  );
};
