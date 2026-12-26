/**
 * Pixel-verified plate regions, tile placements, and asset list for Locus v7.
 * All native plates are 2880×1800 (2× Retina of 1440×900 app points).
 */

export interface Box {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export const PLATE_SIZE = { width: 2880, height: 1800 } as const;

export const PLATE_FILES = {
  p01: "plates/P01-lindholm-before.png",
  p03: "plates/P03-mendez-before.png",
  p04: "plates/P04-bauer-before.png",
  p05: "plates/P05-kowalski-before.png",
  p06: "plates/P06-flags.png",
  p07b: "plates/P07b-scroll.png",
  p08: "plates/P08-lindholm-after.png",
  p09: "plates/P09-quote-p1.png",
  p10: "plates/P10-quote-p2.png",
  p10Clean: "plates/v7/P10-clean.png",
  page1Base: "plates/v7/page1-base.png",
  p13: "plates/P13-model-chooser.png",
  p14: "plates/P14-two-ai.png",
  p16: "plates/P16-blinded.png",
  p17: "plates/P17-revealed.png",
  p18Clean: "plates/P18-prisma-clean.png",
  p19Light: "plates/light/P19-workspace.png",
  p19Dark: "plates/dark/P19-workspace.png",
  locusIcon: "brand/locus-icon.svg",
} as const;

export const ALL_V7_ASSETS: readonly string[] = Object.values(PLATE_FILES);

/** Exact app regions in native plate pixels (2880×1800). */
export const REGIONS = {
  sidebar: { x: 0, y: 0, width: 528, height: 1800 },
  tray: { x: 528, y: 0, width: 1608, height: 1800 },
  page1: { x: 692, y: 140, width: 1280, height: 1656 },
  rightPanel: { x: 2136, y: 0, width: 744, height: 1800 },
  analyzeBtn: { x: 2403, y: 249, width: 210, height: 56 },
  chipP1: { x: 2226, y: 189, width: 88, height: 37 },
  quoteP1World: { x: 823, y: 664, width: 298, height: 25 },
  localModelCard: { x: 1023, y: 461, width: 1226, height: 504 },
  settingsDialog: { x: 581, y: 301, width: 1718, height: 1198 },
  prismaDialog: { x: 981, y: 508, width: 918, height: 783 },
} as const satisfies Record<string, Box>;

/** Keyword flag crops on P01 for the B3 exploded keyword sheet. */
export const KEYWORD_FLAGS = {
  green: { x: 1236, y: 504, width: 250, height: 28 },
  red: { x: 940, y: 662, width: 126, height: 28 },
  blue: { x: 825, y: 696, width: 162, height: 28 },
} as const satisfies Record<string, Box>;

/** High-DPI zoomed PDF tiles aligned to world coordinates inside B4 PageStrip. */
export const PAGE_STRIP_TILES = {
  page1Sharp: {
    src: PLATE_FILES.p06,
    crop: { x: 580, y: 150, width: 1550, height: 1490 },
    scale: 1 / 1.6,
    worldX: 694.5,
    worldY: 450.25,
  },
  quote1Amber: {
    src: PLATE_FILES.p09,
    crop: { x: 801, y: 378, width: 502, height: 39 },
    scale: 1 / 1.7,
    worldX: 824.35,
    worldY: 664.88,
  },
  page2Top: { x: 692, y: 1828, width: 1280, height: 1656 },
  page2Text: {
    src: PLATE_FILES.p07b,
    crop: { x: 580, y: 884, width: 1550, height: 770 },
    scale: 1 / 1.3,
    worldX: 695.1,
    worldY: 1829.5,
  },
  page2SharpClean: {
    src: PLATE_FILES.p10Clean,
    crop: { x: 670, y: 235, width: 1400, height: 400 },
    scale: 1 / 1.7,
    worldX: 818.2,
    worldY: 2319.7,
  },
  quote2Line1: {
    src: PLATE_FILES.p10,
    crop: { x: 870, y: 378, width: 1020, height: 39 },
    scale: 1 / 1.7,
    worldX: 818.2 + (870 - 670) / 1.7,
    worldY: 2319.7 + (378 - 235) / 1.7,
  },
  quote2Line2: {
    src: PLATE_FILES.p10,
    crop: { x: 681, y: 437, width: 91, height: 31 },
    scale: 1 / 1.7,
    worldX: 818.2 + (681 - 670) / 1.7,
    worldY: 2319.7 + (437 - 235) / 1.7,
  },
} as const;
