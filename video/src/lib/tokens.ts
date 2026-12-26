/**
 * Design tokens for the Locus launch film.
 *
 * `COLORS` is the editorial layer synthesized from Lattice + Sheet (`STYLE_DECONSTRUCTION.md`).
 * `APP_THEME` mirrors `crates/locus-app/src/theme.rs` and `color.rs` verbatim.
 */

export type Appearance = "light" | "dark";

export const COLORS = {
  // Light canvas (Lattice warm alabaster)
  paper: "#F5F3EE",
  paperEdge: "#EAE6DD",
  gallery: "#FDFCFA",
  white: "#FFFFFF",
  ink: "#0A0A0B",
  inkSoft: "#55524B",
  inkFaint: "#8A867C",

  // Dark climax canvas — true neutral charcoal per $good-ui (matches Locus dark surfaces cleanly)
  obsidian: "#0B0B0C",
  obsidianLift: "#161618",
  bone: "#F4F3F0",
  boneSoft: "#A1A1A6",

  // Ambient pastel washes echoing Locus highlight colors
  washAmber: "#F3E3BC",
  washSage: "#D5E2D3",
  washBlue: "#DBE4F5",

  // Brand blue
  blue: "#2563EB",
  blueBright: "#3B82F6",
  blueSoft: "#60A5FA",
  blueDeep: "#1D4ED8",

  // Semantic verdict colors
  greenLight: "#1D8A56",
  greenDark: "#4ADE80",
  redLight: "#CF3A3A",
  redDark: "#F87171",
  amberLight: "#B46D12",
  amberDark: "#F5B942",
} as const;

export interface AppPalette {
  readonly window: string;
  readonly tray: string;
  readonly sidebar: string;
  readonly card: string;
  readonly popover: string;
  readonly text: string;
  readonly textSecondary: string;
  readonly textMuted: string;
  readonly hoverFill: string;
  readonly selectedFill: string;
  readonly hairline: string;
  readonly accentText: string;
  readonly green: string;
  readonly greenSoft: string;
  readonly amber: string;
  readonly amberSoft: string;
  readonly red: string;
  readonly redSoft: string;
}

export const APP_THEME: Readonly<Record<Appearance, AppPalette>> = {
  light: {
    window: "#F8F8F9",
    tray: "#F1F2F3",
    sidebar: "#ECEDEF",
    card: "#FEFEFE",
    popover: "#FDFDFD",
    text: "#0A0A0B",
    textSecondary: "#4E4E4F",
    textMuted: "#5E5F60",
    hoverFill: "rgba(0, 0, 0, 0.045)",
    selectedFill: "rgba(0, 0, 0, 0.075)",
    hairline: "rgba(0, 0, 0, 0.08)",
    accentText: "#1D4ED8",
    green: "#1D8A56",
    greenSoft: "rgba(29, 138, 86, 0.13)",
    amber: "#B46D12",
    amberSoft: "rgba(245, 180, 35, 0.19)",
    red: "#CF3A3A",
    redSoft: "rgba(207, 58, 58, 0.12)",
  },
  dark: {
    window: "#0C0C0D",
    tray: "#121213",
    sidebar: "#151617",
    card: "#202022",
    popover: "#262728",
    text: "#F0F0F0",
    textSecondary: "#B8B9BA",
    textMuted: "#9E9E9F",
    hoverFill: "rgba(255, 255, 255, 0.06)",
    selectedFill: "rgba(255, 255, 255, 0.105)",
    hairline: "rgba(255, 255, 255, 0.10)",
    accentText: "#60A5FA",
    green: "#4ADE80",
    greenSoft: "rgba(74, 222, 128, 0.16)",
    amber: "#F5B942",
    amberSoft: "rgba(245, 185, 66, 0.18)",
    red: "#F87171",
    redSoft: "rgba(248, 113, 113, 0.19)",
  },
};

/** Text highlight fills matching Locus PDF overlays. */
export const HIGHLIGHTS = {
  /** Active evidence highlight — the film's central visual motif. */
  amber: "rgba(255, 196, 32, 0.62)",
  amberSolid: "#FFDA75",
  green: "rgba(167, 243, 208, 0.50)",
  red: "rgba(254, 202, 202, 0.54)",
  blue: "rgba(191, 219, 254, 0.52)",
  citation: "rgba(253, 230, 138, 0.26)",
} as const;

export const FONTS = {
  /** Inter for film-layer captions and clean UI callouts. */
  ui: '"Inter", -apple-system, BlinkMacSystemFont, sans-serif',
  /** Geist neo-grotesque display for headlines, chapter titles, giant numbers, and wordmark. */
  display: '"Geist", "Inter", -apple-system, BlinkMacSystemFont, sans-serif',
  paper: '"Times New Roman", Georgia, serif',
  /** Geist Mono strictly for literal filenames and machine tokens. */
  mono: '"Geist Mono", "SF Mono", Menlo, monospace',
} as const;

export const RADII = { sm: 6, md: 10, window: 18, pill: 999 } as const;

export const SHADOWS = {
  card: "0 1px 2px rgba(13, 16, 22, 0.06), 0 4px 14px rgba(13, 16, 22, 0.06)",
  popover: "0 2px 6px rgba(13, 16, 22, 0.08), 0 12px 32px rgba(13, 16, 22, 0.14)",
  windowResting:
    "0 1px 2px rgba(13, 16, 22, 0.10), 0 8px 20px -6px rgba(13, 16, 22, 0.14), 0 28px 60px -18px rgba(13, 16, 22, 0.22)",
  windowFloating:
    "0 2px 4px rgba(13, 16, 22, 0.10), 0 18px 36px -10px rgba(13, 16, 22, 0.20), 0 60px 120px -28px rgba(13, 16, 22, 0.36)",
} as const;

/** Fixed Lattice-inspired aperture + rail layout geometry at 1920x1080. */
export const LAYOUT = {
  railX: 80,
  railWidth: 384,
  apertureX: 520,
  apertureY: 122,
  apertureWidth: 1336,
  apertureHeight: 836,
  apertureRadius: 18,
  /** Plate capture pixel dimensions (2x Retina of 1440x900). */
  plateWidth: 2880,
  plateHeight: 1800,
  /** Resting zoom that fits 2880x1800 cleanly into the 1336x836 aperture. */
  restingZoom: 1336 / 2880,
} as const;
