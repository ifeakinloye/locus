import type { CSSProperties, FC } from "react";

import { COLORS, FONTS, SHADOWS } from "../lib/tokens";
import { LINDHOLM, OTHER_PAPERS, type Paper } from "./PaperCard";

export const SOURCE_CARD = { width: 300, height: 392, radius: 24 } as const;

export type SourceKind = "covidence" | "rayyan" | "ris" | "folder";

const LABELS: Readonly<Record<SourceKind, string>> = {
  covidence: "covidence.csv",
  rayyan: "rayyan.csv",
  ris: "library.ris",
  folder: "PDFs",
};

/** The same four synthetic records, as each export lists them. */
const RECORDS = [
  { title: "Digital CBT for GAD…", author: "Lindholm", year: 2024, id: "#1042" },
  { title: "Transitional-Age Vid…", author: "Mendez", year: 2025, id: "#1043" },
  { title: "Rural Pediatric Tele…", author: "Bauer", year: 2023, id: "#1044" },
  { title: "Stepped-Care Digital…", author: "Kowalski", year: 2024, id: "#1045" },
] as const;

const RIS_LINES = [
  "TY  - JOUR",
  "AU  - Lindholm, A.",
  "PY  - 2024",
  "ER  - ",
  "TY  - JOUR",
  "AU  - Mendez, L.",
  "PY  - 2025",
  "ER  - ",
  "TY  - JOUR",
] as const;

// ---------------------------------------------------------------------------
// Folder geometry (card-local px)
// ---------------------------------------------------------------------------

const POCKET = { left: 26, right: 274, top: 242, bottom: 366 } as const;

export interface FolderSlot {
  readonly paper: Paper;
  /** Paper center in card-local px. */
  readonly x: number;
  readonly y: number;
}

/** Scale of each paper while it sits in the folder. */
export const FOLDER_PAPER_SCALE = 0.5;

/** Front to back: Lindholm, Mendez, Bauer, Kowalski. Each one peeks above and right of the last. */
export const FOLDER_SLOTS: readonly [FolderSlot, FolderSlot, FolderSlot, FolderSlot] = [
  { paper: LINDHOLM, x: 114, y: 222 },
  { paper: OTHER_PAPERS[0], x: 138, y: 210 },
  { paper: OTHER_PAPERS[1], x: 162, y: 198 },
  { paper: OTHER_PAPERS[2], x: 186, y: 186 },
];

/**
 * The folder's front pocket. `open` 0 → 1 drops its top edge to the bottom, uncovering the papers.
 * SVG path, so the moving edge never snaps to whole pixels.
 */
export const FolderPocket: FC<{ readonly open: number }> = ({ open }) => {
  const top = POCKET.top + (POCKET.bottom - POCKET.top) * open;
  const h = POCKET.bottom - top;
  const r = Math.min(16, h / 2);
  const { left, right, bottom } = POCKET;

  return (
    <svg
      width={SOURCE_CARD.width}
      height={SOURCE_CARD.height}
      viewBox={`0 0 ${SOURCE_CARD.width} ${SOURCE_CARD.height}`}
      style={{ position: "absolute", left: 0, top: 0, display: "block", overflow: "visible" }}
    >
      <path
        d={`M ${left} ${top + r} Q ${left} ${top} ${left + r} ${top} H ${right - r} Q ${right} ${top} ${right} ${top + r} V ${bottom - r} Q ${right} ${bottom} ${right - r} ${bottom} H ${left + r} Q ${left} ${bottom} ${left} ${bottom - r} Z`}
        fill="#E6E3DA"
        stroke="rgba(10, 10, 11, 0.12)"
        strokeWidth="1.5"
      />
    </svg>
  );
};

// ---------------------------------------------------------------------------
// Faces
// ---------------------------------------------------------------------------

const rowText: CSSProperties = {
  fontFamily: FONTS.mono,
  fontSize: 18,
  lineHeight: "25px",
  whiteSpace: "pre",
};

const CsvBody: FC<{ readonly header: readonly string[]; readonly withId: boolean }> = ({
  header,
  withId,
}) => (
  <div style={{ position: "absolute", left: 22, right: 18, top: 78 }}>
    <div style={{ ...rowText, fontWeight: 600, color: COLORS.ink, paddingBottom: 7 }}>
      {header.map((line) => (
        <div key={line}>{line}</div>
      ))}
    </div>
    {RECORDS.map((r) => (
      <div
        key={r.author}
        style={{ ...rowText, borderTop: "1px solid rgba(10, 10, 11, 0.09)", padding: "5px 0" }}
      >
        <div style={{ color: COLORS.ink }}>{r.title}</div>
        <div style={{ color: COLORS.inkSoft }}>
          {withId ? `${r.author}, ${r.year}, ${r.id}` : `${r.author}, ${r.year}`}
        </div>
      </div>
    ))}
  </div>
);

const RisBody: FC = () => (
  <div style={{ position: "absolute", left: 22, right: 18, top: 82 }}>
    {RIS_LINES.map((line, i) => (
      <div
        key={`${i}-${line}`}
        style={{
          ...rowText,
          fontSize: 20,
          lineHeight: "31px",
          color: line.startsWith("TY") || line.startsWith("ER") ? COLORS.inkFaint : COLORS.ink,
        }}
      >
        {line}
      </div>
    ))}
  </div>
);

const FolderBack: FC = () => (
  <svg
    width={SOURCE_CARD.width}
    height={SOURCE_CARD.height}
    viewBox={`0 0 ${SOURCE_CARD.width} ${SOURCE_CARD.height}`}
    style={{ position: "absolute", left: 0, top: 0, display: "block" }}
  >
    <path
      d="M 26 100 Q 26 86 40 86 H 112 Q 122 86 128 94 L 138 108 H 260 Q 274 108 274 122 V 352 Q 274 366 260 366 H 40 Q 26 366 26 352 Z"
      fill="#D5D1C6"
    />
  </svg>
);

/**
 * One 300×392 white source card (front face), untransformed. The folder face holds only its back
 * panel: B2 draws the four papers and `FolderPocket` as separate planes over it, so nothing is
 * ever swapped when they leave.
 */
export const SourceCard: FC<{ readonly kind: SourceKind }> = ({ kind }) => (
  <div
    style={{
      position: "relative",
      width: SOURCE_CARD.width,
      height: SOURCE_CARD.height,
      borderRadius: SOURCE_CARD.radius,
      background: COLORS.white,
      boxShadow: SHADOWS.popover,
      overflow: "hidden",
    }}
  >
    <div
      style={{
        position: "absolute",
        left: 22,
        top: 20,
        fontFamily: FONTS.mono,
        fontSize: 26,
        lineHeight: "34px",
        fontWeight: 600,
        color: COLORS.ink,
      }}
    >
      {LABELS[kind]}
    </div>
    {kind === "covidence" ? (
      <CsvBody header={["Title, Authors, Year,", "Covidence #"]} withId />
    ) : null}
    {kind === "rayyan" ? <CsvBody header={["title, authors, year"]} withId={false} /> : null}
    {kind === "ris" ? <RisBody /> : null}
    {kind === "folder" ? <FolderBack /> : null}
  </div>
);
