/**
 * Single source of truth for v7 beat frame ranges, headline schedule, and key sync frames.
 * 48.0 s · 2880 frames @ 60fps · 1920×1080.
 */

export const BEATS = {
  b1Intro: { start: 0, end: 300 },
  b2Import: { start: 300, end: 732 },
  b3Explode: { start: 732, end: 1036 },
  b4Verify: { start: 1036, end: 1716 },
  b5Judge: { start: 1716, end: 2112 },
  b6YourAi: { start: 2112, end: 2520 },
  b7Export: { start: 2520, end: 2880 },
} as const;

export const JOINS = [300, 732, 1036, 1716, 2112, 2520] as const;

export type HeadlinePlacement = "top" | "pagePaper" | "zeroBytes";

export interface HeadlineEntry {
  readonly id: string;
  readonly inFrame: number;
  readonly outFrame: number;
  readonly text: string;
  readonly placement: HeadlinePlacement;
  readonly tone?: "ink" | "bone";
}

/**
 * Top/stage headline schedule (h1 & h2 are rendered inside B1's morphing highlight block
 * so the white text clips pixel-accurately to the blue document morph; h11 is rendered as
 * the stacked "0 bytes" block synced with the B6 dark wipe).
 */
export const INTRO_COPY = {
  h1Line1: "Screen full-text PDFs",
  h1Highlight: "right on desktop",
  h2Line1: "Import, screen and export",
  h2Highlight: "in one workspace",
} as const;

export const HEADLINES: readonly HeadlineEntry[] = [
  {
    id: "h3",
    inFrame: 316,
    outFrame: 432,
    text: "Import from Covidence, Rayyan, RIS or a folder",
    placement: "top",
    tone: "ink",
  },
  {
    id: "h4",
    inFrame: 446,
    outFrame: 660,
    text: "Each PDF finds its record",
    placement: "top",
    tone: "ink",
  },
  {
    id: "h5",
    inFrame: 740,
    outFrame: 1366,
    text: "Every criterion, checked against the full text",
    placement: "top",
    tone: "ink",
  },
  {
    id: "h6",
    inFrame: 1604,
    outFrame: 1712,
    text: "See the exact quote behind every verdict",
    placement: "pagePaper",
    tone: "ink",
  },
  {
    id: "h7",
    inFrame: 1788,
    outFrame: 1950,
    text: "Hide the AI until you decide",
    placement: "top",
    tone: "ink",
  },
  {
    id: "h8",
    inFrame: 1976,
    outFrame: 2110,
    text: "Compare two AI models. You make the call.",
    placement: "top",
    tone: "ink",
  },
  {
    id: "h9",
    inFrame: 2136,
    outFrame: 2240,
    text: "Use the AI you already have",
    placement: "top",
    tone: "ink",
  },
  {
    id: "h10",
    inFrame: 2254,
    outFrame: 2374,
    text: "Or run one on your Mac",
    placement: "top",
    tone: "ink",
  },
  {
    id: "h12",
    inFrame: 2536,
    outFrame: 2640,
    text: "Export PRISMA counts, Covidence notes and CSVs",
    placement: "top",
    tone: "bone",
  },
] as const;

export const ZERO_BYTES_COPY = {
  inFrame: 2400,
  outFrame: 2518,
  wipeStart: 2448,
  wipeEnd: 2508,
  big: "0 bytes",
  sub: "of your papers leave your Mac",
  qualifier: "With a local model. The model itself downloads once.",
} as const;
