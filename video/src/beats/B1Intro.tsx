import type { FC } from "react";

import { BlueDoc } from "../components/BlueDoc";
import { IconLSvg, IconTileSvg } from "../components/IconLayers";
import { blueDocAt } from "../lib/handoffs";
import { glide, lerp, poseTransform, ramp, smootherstep } from "../lib/motion";
import { INTRO_COPY } from "../lib/timeline";
import { COLORS, FONTS } from "../lib/tokens";

/** Icon layout size in px; it is scaled down to 120 px later. */
const ICON = 300;
const ICON_START = { x: 690, y: 540 } as const;
const ICON_REST = { x: 960, y: 236, size: 120 } as const;
/** Center of the blue page inside the 1024 icon, relative to the icon center, at 300 px. */
const PAGE_OFFSET = { x: ((638 - 512) * ICON) / 1024, y: ((413 - 512) * ICON) / 1024 } as const;
/** Right edge of the squircle tile, from the icon center, in units of the icon size. */
const TILE_EDGE = (924 - 512) / 1024;

const WORD = { left: 880, width: 760, height: 264 } as const;

const FONT_SIZE = 90;
const LINE1_CENTER_Y = 462;
/** Fixed box for the white text; clipped to the live block rectangle. */
const BLOCK_TEXT = { width: 880, height: 150 } as const;

/** Icon tile/L placement: settle (0..54), move up (66..114), leave upward (288..318). */
function iconAt(frame: number) {
  const apart = 1 - ramp(frame, 0, 54, glide);
  const move = ramp(frame, 66, 114, glide);
  const exit = ramp(frame, 288, 318, smootherstep);
  return {
    apart,
    x: lerp(ICON_START.x, ICON_REST.x, move),
    y: lerp(ICON_START.y, ICON_REST.y, move) - 380 * exit,
    scale: lerp(1, ICON_REST.size / ICON, move),
    rx: 12 * apart,
    ry: -24 * apart,
  };
}

/**
 * Tile and L (the page is the separate `BlueDoc`). Exported so B2 finishes the f288..318 exit
 * with the identical picture across the f300 join.
 */
export const IntroIcon: FC<{ readonly frame: number }> = ({ frame }) => {
  // Fully above the frame from f318.
  if (frame >= 318) return null;
  const icon = iconAt(frame);

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: 0,
        height: 0,
        transformStyle: "preserve-3d",
        transformOrigin: "0 0",
        transform: poseTransform({ x: icon.x, y: icon.y, rx: icon.rx, ry: icon.ry, scale: icon.scale }),
      }}
    >
      <div
        style={{
          position: "absolute",
          left: -ICON / 2,
          top: -ICON / 2,
          width: ICON,
          height: ICON,
          transform: poseTransform({ x: 0, y: 0, z: 0 }),
        }}
      >
        <IconTileSvg size={ICON} idPrefix="intro-tile" />
      </div>
      <div
        style={{
          position: "absolute",
          left: -ICON / 2,
          top: -ICON / 2,
          width: ICON,
          height: ICON,
          transform: poseTransform({ x: 0, y: 0, z: 0.04 + 46 * icon.apart }),
        }}
      >
        <IconLSvg size={ICON} idPrefix="intro-l" />
      </div>
    </div>
  );
};

/** The blue page: rotates with the icon while settling, then follows `blueDocAt`. */
const IntroPage: FC<{ readonly frame: number }> = ({ frame }) => {
  const doc = blueDocAt(frame);
  const icon = iconAt(frame);

  // While the icon is tilted, orbit the page around the icon center (rotateX then rotateY).
  const a = (icon.rx * Math.PI) / 180;
  const b = (icon.ry * Math.PI) / 180;
  const depth = 104 * icon.apart;
  const x1 = PAGE_OFFSET.x * Math.cos(b) + depth * Math.sin(b);
  const z1 = -PAGE_OFFSET.x * Math.sin(b) + depth * Math.cos(b);
  const y2 = PAGE_OFFSET.y * Math.cos(a) - z1 * Math.sin(a);
  const z2 = PAGE_OFFSET.y * Math.sin(a) + z1 * Math.cos(a);

  // Rotation terms are exactly zero once the icon is flat (f54). The 0.08 px keeps the page off
  // the tile's plane while they overlap, and is gone before the block lands.
  const lift = 0.08 * (1 - ramp(frame, 66, 114));

  return (
    <BlueDoc
      state={{
        ...doc,
        cx: doc.cx + x1 - PAGE_OFFSET.x,
        cy: doc.cy + y2 - PAGE_OFFSET.y,
        z: doc.z + z2 + lift,
      }}
      rx={icon.rx}
      ry={icon.ry}
      // One pass of light as the block lands, one after it widens.
      sheen={ramp(frame, 112, 158) + ramp(frame, 220, 266)}
    />
  );
};

/** "Locus", wiped away left to right behind the departing tile's edge. */
const Wordmark: FC<{ readonly frame: number }> = ({ frame }) => {
  const icon = iconAt(frame);
  const tileRight = icon.x + TILE_EDGE * ICON * icon.scale;
  const edge = tileRight + 760 * ramp(frame, 68, 100, smootherstep);
  const clipLeft = Math.max(0, edge - WORD.left);
  // Fully clipped, so unmounting changes no pixel.
  if (clipLeft >= WORD.width) return null;

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: WORD.width,
        height: WORD.height,
        transform: poseTransform({ x: WORD.left, y: ICON_START.y - WORD.height / 2 }),
        clipPath: `inset(0 0 0 ${clipLeft.toFixed(3)}px)`,
        fontFamily: FONTS.display,
        fontSize: 220,
        lineHeight: `${WORD.height}px`,
        fontWeight: 600,
        letterSpacing: "-0.035em",
        color: COLORS.ink,
        whiteSpace: "nowrap",
      }}
    >
      Locus
    </div>
  );
};

/** One headline line: words rise 22 px over 20 frames, 4 frames apart. */
const Words: FC<{
  readonly text: string;
  readonly frame: number;
  readonly inFrame: number;
  readonly color: string;
}> = ({ text, frame, inFrame, color }) => (
  <div
    style={{
      display: "flex",
      justifyContent: "center",
      gap: "0 0.24em",
      fontFamily: FONTS.display,
      fontSize: FONT_SIZE,
      lineHeight: `${BLOCK_TEXT.height}px`,
      height: BLOCK_TEXT.height,
      fontWeight: 600,
      letterSpacing: "-0.03em",
      whiteSpace: "nowrap",
      color,
    }}
  >
    {text.split(" ").map((word, i) => {
      const u = ramp(frame, inFrame + i * 4, inFrame + i * 4 + 20, glide);
      return (
        <span
          key={`${i}-${word}`}
          style={{
            display: "inline-block",
            opacity: u,
            transform: poseTransform({ x: 0, y: (1 - u) * 22 }),
          }}
        >
          {word}
        </span>
      );
    })}
  </div>
);

/** Lines of the headline turned past: h1 to h2, then h2 out before the block becomes a card. */
const rollAt = (frame: number): number =>
  ramp(frame, 186, 218, smootherstep) + ramp(frame, 282, 298, smootherstep);

/**
 * Ink line above the block. It turns on the same roll as the white text, so the next line rises
 * from behind the block's top edge. The old one leaves through a soft edge above.
 */
const TopLine: FC<{ readonly frame: number }> = ({ frame }) => {
  const roll = rollAt(frame);
  if (frame < 84 || roll >= 2) return null;

  // The plane itself rolls and its window counter-moves. Rolling text inside a still, masked
  // box snaps it to whole pixels, which shows as a jolt at each end of the ease.
  const top = BLOCK_TEXT.height * roll;
  const window =
    `linear-gradient(to bottom, transparent ${top.toFixed(3)}px, #000 ${(top + 44).toFixed(3)}px, ` +
    `#000 ${(top + BLOCK_TEXT.height).toFixed(3)}px, transparent ${(top + BLOCK_TEXT.height).toFixed(3)}px)`;

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: 1920,
        height: BLOCK_TEXT.height * 2,
        maskImage: window,
        WebkitMaskImage: window,
        transform: poseTransform({ x: 0, y: LINE1_CENTER_Y - BLOCK_TEXT.height / 2 - top }),
      }}
    >
      <Words text={INTRO_COPY.h1Line1} frame={frame} inFrame={84} color={COLORS.ink} />
      {/* Outside the window until the roll, so it is fully covered while its words rise. */}
      <Words text={INTRO_COPY.h2Line1} frame={frame} inFrame={140} color={COLORS.ink} />
    </div>
  );
};

/** White highlight text, clipped to the block and rolling from h1 to h2 inside it. */
const BlockText: FC<{ readonly frame: number }> = ({ frame }) => {
  const roll = rollAt(frame);
  if (frame < 92 || roll >= 2) return null;

  const doc = blueDocAt(frame);
  const insetX = Math.max(0, (BLOCK_TEXT.width - doc.width) / 2);
  const insetY = Math.max(0, (BLOCK_TEXT.height - doc.height) / 2);
  // While the block is still growing into its h1 width, the text shrinks with it so no glyph
  // is cut. Laid out at full size, scaled down.
  const fit = Math.min(1, doc.width / 760);

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: BLOCK_TEXT.width,
        height: BLOCK_TEXT.height,
        transform: poseTransform({
          x: doc.cx - BLOCK_TEXT.width / 2,
          y: doc.cy - BLOCK_TEXT.height / 2,
          z: doc.z + 0.5,
        }),
        clipPath: `inset(${insetY.toFixed(3)}px ${insetX.toFixed(3)}px round ${doc.radius.toFixed(3)}px)`,
      }}
    >
      <div
        style={{
          transformOrigin: `50% ${BLOCK_TEXT.height / 2}px`,
          transform: poseTransform({
            x: 0,
            y: -BLOCK_TEXT.height * roll * fit,
            scale: fit,
          }),
        }}
      >
        <Words text={INTRO_COPY.h1Highlight} frame={frame} inFrame={92} color={COLORS.white} />
        {/* Sits below the clip until the roll, so it is fully covered before f186. */}
        <Words text={INTRO_COPY.h2Highlight} frame={frame} inFrame={150} color={COLORS.white} />
      </div>
    </div>
  );
};

/** B1 · Intro · global f0..300. */
export const B1Intro: FC<{ readonly frame: number }> = ({ frame }) => (
  <>
    <Wordmark frame={frame} />
    <IntroIcon frame={frame} />
    <IntroPage frame={frame} />
    <TopLine frame={frame} />
    <BlockText frame={frame} />
  </>
);
