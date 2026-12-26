import type { FC } from "react";
import { Img, staticFile } from "remotion";

import { poseTransform, type Pose } from "../lib/motion";
import { PLATE_FILES, PLATE_SIZE, REGIONS } from "../lib/plates";
import { COLORS, FONTS, SHADOWS } from "../lib/tokens";

const CARD_WIDTH = 316;
const FOOT_HEIGHT = 74;
/** Screen px per plate px at card size: 316 / 1280 (the spec's "0.247"). */
const CARD_SCALE = CARD_WIDTH / REGIONS.page1.width;
/** Page rows (plate px) visible above the foot. */
const CROP_HEIGHT = 1480;

export const PAPER_CARD = {
  width: CARD_WIDTH,
  /** 439.4: the spec's "440", kept exact so the f660 lift starts from the same geometry. */
  height: CROP_HEIGHT * CARD_SCALE + FOOT_HEIGHT,
  pageHeight: CROP_HEIGHT * CARD_SCALE,
  cropHeight: CROP_HEIGHT,
  foot: FOOT_HEIGHT,
  scale: CARD_SCALE,
  radius: 14,
} as const;

/**
 * Resting shadow of the hero Page 1 plane from f732 ("extra shadow at 25%·c" in the storyboard):
 * a 1280×1656 element in app-world pixels at z 0, under the page at z 0.02.
 * B3 must draw the same three values at f732.
 */
export const HERO_PAGE_SHADOW = {
  boxShadow: SHADOWS.windowFloating,
  borderRadius: 12,
  opacity: 0.25,
} as const;

/** The card's page plate. `page1Base` is already cropped to the page box; the others are full plates. */
export interface PaperPlate {
  readonly src: string;
  readonly precropped: boolean;
}

export interface Paper {
  readonly id: string;
  readonly plate: PaperPlate;
  readonly fileName: string;
  readonly citation: string;
}

export const LINDHOLM: Paper = {
  id: "lindholm",
  plate: { src: PLATE_FILES.page1Base, precropped: true },
  fileName: "download (3).pdf",
  citation: "Lindholm et al., 2024",
};

export const OTHER_PAPERS: readonly [Paper, Paper, Paper] = [
  {
    id: "mendez",
    plate: { src: PLATE_FILES.p03, precropped: false },
    fileName: "fulltext_final.pdf",
    citation: "Mendez et al., 2025",
  },
  {
    id: "bauer",
    plate: { src: PLATE_FILES.p04, precropped: false },
    fileName: "article-2.pdf",
    citation: "Bauer et al., 2023",
  },
  {
    id: "kowalski",
    plate: { src: PLATE_FILES.p05, precropped: false },
    fileName: "main.pdf",
    citation: "Kowalski et al., 2024",
  },
];

/**
 * The page image at native world size (1280×1656), positioned at its parent's origin.
 * Shared by the card face and the f732 hero plane so both sample identical pixels.
 */
export const PageImage: FC<{ readonly plate: PaperPlate }> = ({ plate }) => (
  <Img
    src={staticFile(plate.src)}
    style={{
      position: "absolute",
      left: plate.precropped ? 0 : -REGIONS.page1.x,
      top: plate.precropped ? 0 : -REGIONS.page1.y,
      width: plate.precropped ? REGIONS.page1.width : PLATE_SIZE.width,
      height: plate.precropped ? REGIONS.page1.height : PLATE_SIZE.height,
      maxWidth: "none",
      display: "block",
    }}
  />
);

/** Citation type and the mark slot before it. `RecordPill` shares both so its words land in place. */
export const CITATION_TEXT = {
  fontFamily: FONTS.ui,
  fontSize: 26,
  fontWeight: 600,
  letterSpacing: "-0.015em",
  whiteSpace: "nowrap",
} as const;
export const FOOT_MARK = { size: 24, gap: 8 } as const;

/** Green "matched" tick. `draw` 0 to 1 pops the disc, then strokes the tick. */
const MatchCheck: FC<{ readonly draw: number }> = ({ draw }) => (
  <svg
    width={FOOT_MARK.size}
    height={FOOT_MARK.size}
    viewBox="0 0 24 24"
    style={{ display: "block", flex: "none", overflow: "visible" }}
  >
    <circle cx="12" cy="12" r={11 * Math.min(1, draw * 2)} fill={COLORS.greenLight} />
    <path
      d="M 7 12.4 L 10.6 16 L 17.2 8.8"
      fill="none"
      stroke={COLORS.white}
      strokeWidth="2.4"
      strokeLinecap="round"
      strokeLinejoin="round"
      pathLength={1}
      strokeDasharray="1 1"
      strokeDashoffset={1 - Math.max(0, draw * 2 - 1)}
      opacity={draw > 0.5 ? 1 : 0}
    />
  </svg>
);

/**
 * The 74px foot: messy filename rolls up into the citation. Both lines are always mounted;
 * the foot's own `overflow: hidden` covers whichever line is out of the window.
 */
export const PaperFoot: FC<{
  readonly paper: Paper;
  readonly roll: number;
  /** 0 to 1 draw of the green match tick beside the citation. */
  readonly check?: number;
  readonly textOpacity?: number;
}> = ({ paper, roll, check = 0, textOpacity = 1 }) => {
  const line = {
    position: "absolute",
    left: 0,
    top: 0,
    width: PAPER_CARD.width,
    height: PAPER_CARD.foot,
    lineHeight: `${PAPER_CARD.foot}px`,
    textAlign: "center",
    whiteSpace: "nowrap",
    fontSize: 26,
  } as const;

  return (
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: PAPER_CARD.width,
        height: PAPER_CARD.foot,
        overflow: "hidden",
        background: COLORS.white,
        borderTop: "1px solid rgba(10, 10, 11, 0.10)",
        boxSizing: "border-box",
      }}
    >
      <div
        style={{
          ...line,
          fontFamily: FONTS.mono,
          fontWeight: 500,
          color: COLORS.inkSoft,
          opacity: textOpacity,
          transform: poseTransform({ x: 0, y: -roll * PAPER_CARD.foot }),
        }}
      >
        {paper.fileName}
      </div>
      <div
        style={{
          ...line,
          ...CITATION_TEXT,
          display: "flex",
          alignItems: "center",
          justifyContent: "center",
          gap: FOOT_MARK.gap,
          color: COLORS.ink,
          opacity: textOpacity,
          transform: poseTransform({ x: 0, y: (1 - roll) * PAPER_CARD.foot }),
        }}
      >
        <MatchCheck draw={check} />
        <span>{paper.citation}</span>
      </div>
    </div>
  );
};

/** 316×440 paper card: real page crop plus foot. `pose` places its top-left corner. */
export const PaperCard: FC<{
  readonly paper: Paper;
  readonly roll: number;
  readonly check?: number;
  readonly pose: Pose;
  readonly backfaceHidden?: boolean;
}> = ({ paper, roll, check = 0, pose, backfaceHidden = false }) => (
  <div
    style={{
      position: "absolute",
      left: 0,
      top: 0,
      width: PAPER_CARD.width,
      height: PAPER_CARD.height,
      transformOrigin: "50% 50%",
      transform: poseTransform(pose),
      backfaceVisibility: backfaceHidden ? "hidden" : "visible",
      WebkitBackfaceVisibility: backfaceHidden ? "hidden" : "visible",
      borderRadius: PAPER_CARD.radius,
      overflow: "hidden",
      background: COLORS.white,
      boxShadow: SHADOWS.popover,
    }}
  >
    <div
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: PAPER_CARD.width,
        height: PAPER_CARD.pageHeight,
        overflow: "hidden",
      }}
    >
      <div
        style={{
          position: "absolute",
          left: 0,
          top: 0,
          width: REGIONS.page1.width,
          height: REGIONS.page1.height,
          transformOrigin: "0 0",
          transform: poseTransform({ x: 0, y: 0, scale: PAPER_CARD.scale }),
        }}
      >
        <PageImage plate={paper.plate} />
      </div>
    </div>
    <div style={{ position: "absolute", left: 0, top: PAPER_CARD.pageHeight }}>
      <PaperFoot paper={paper} roll={roll} check={check} />
    </div>
  </div>
);
