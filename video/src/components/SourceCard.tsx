import type { CSSProperties, FC } from "react";

import { poseTransform } from "../lib/motion";
import { COLORS, FONTS, SHADOWS } from "../lib/tokens";
import { CITATION_TEXT, FOOT_MARK, LINDHOLM, OTHER_PAPERS, type Paper } from "./PaperCard";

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
  "AU  - Bauer, J.",
  "PY  - 2023",
  "ER  - ",
  "TY  - JOUR",
  "AU  - Kowalski, M.",
  "PY  - 2024",
  "ER  - ",
  "TY  - JOUR",
  "AU  - Lindholm, A.",
  "PY  - 2024",
] as const;

// ---------------------------------------------------------------------------
// Records that leave a card and find their PDF
// ---------------------------------------------------------------------------

export interface RecordSource {
  readonly kind: Exclude<SourceKind, "folder">;
  readonly author: string;
  readonly year: string;
  readonly tag: "CSV" | "RIS";
  /** The record's lines inside the card, card-local px. */
  readonly rowTop: number;
  readonly rowHeight: number;
}

/** Row order: Lindholm, Mendez, Bauer, Kowalski. Boxes match `CsvBody` and `RisBody` below. */
export const RECORD_SOURCES: readonly [RecordSource, RecordSource, RecordSource, RecordSource] = [
  { kind: "covidence", author: "Lindholm", year: "2024", tag: "CSV", rowTop: 136, rowHeight: 60 },
  { kind: "rayyan", author: "Mendez", year: "2025", tag: "CSV", rowTop: 172, rowHeight: 60 },
  { kind: "ris", author: "Bauer", year: "2023", tag: "RIS", rowTop: 109, rowHeight: 54 },
  { kind: "ris", author: "Kowalski", year: "2024", tag: "RIS", rowTop: 217, rowHeight: 54 },
];

export const RECORD_PILL = { width: 304, height: 54 } as const;

/**
 * One metadata record, lifted out of an export. Its words sit exactly where the same words of
 * `citation` sit in the paper's foot. Docked, the capsule retracts leftward to its mark: whatever
 * it uncovers is already the finished citation, so nothing ever cross-fades.
 *
 * Everything is placed inside one box as wide as the citation, so the CSS percentages below find
 * the mark without measuring any text.
 */
export const RecordPill: FC<{
  readonly record: RecordSource;
  readonly citation: string;
  /** 0 to 1: the capsule shrinks from full width to a circle around the mark. */
  readonly retract?: number;
  /** 1 to 0: that circle closes. */
  readonly close?: number;
}> = ({ record, citation, retract = 0, close = 1 }) => {
  const { width, height } = RECORD_PILL;
  const ring = height - 2 * (height / 2 - FOOT_MARK.size / 2 - 7);
  const u = retract;
  const side = `(100% - ${width}px) / 2`;
  const left = `calc(${side} * ${1 - u} - ${((ring - FOOT_MARK.size) / 2) * u}px)`;
  const right = `calc(${side} * ${1 - u} + (100% - ${(ring + FOOT_MARK.size) / 2}px) * ${u})`;
  const inset = ((height - ring) / 2) * u;

  return (
    <div
      style={{
        width,
        height,
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
      }}
    >
      <div
        style={{
          ...CITATION_TEXT,
          position: "relative",
          height,
          display: "flex",
          alignItems: "center",
          transformOrigin: `${FOOT_MARK.size / 2}px 50%`,
          transform: poseTransform({ x: 0, y: 0, scale: close }),
        }}
      >
        {/* Sizes the box. */}
        <span style={{ visibility: "hidden", marginLeft: FOOT_MARK.size + FOOT_MARK.gap }}>{citation}</span>
        <div
          style={{
            position: "absolute",
            left,
            right,
            top: inset,
            bottom: inset,
            borderRadius: height / 2,
            background: COLORS.white,
            boxShadow: SHADOWS.popover,
          }}
        />
        {/* Words, cut off by the capsule's own right end. */}
        <div style={{ position: "absolute", inset: 0, clipPath: `inset(0px ${right} 0px -40px)` }}>
          <span
            style={{
              position: "absolute",
              left: FOOT_MARK.size + FOOT_MARK.gap,
              lineHeight: `${height}px`,
              color: COLORS.ink,
            }}
          >
            {record.author} {record.year}
          </span>
          <div
            style={{
              position: "absolute",
              right: `calc(${side} + 13px)`,
              top: (height - 28) / 2,
              height: 28,
              padding: "0 8px",
              borderRadius: 14,
              background: "rgba(37, 99, 235, 0.10)",
              color: COLORS.blue,
              fontFamily: FONTS.mono,
              fontSize: 18,
              fontWeight: 600,
              letterSpacing: 0,
              lineHeight: "28px",
            }}
          >
            {record.tag}
          </div>
        </div>
        <div
          style={{
            position: "absolute",
            left,
            right,
            top: inset,
            bottom: inset,
            borderRadius: height / 2,
            boxShadow: `inset 0 0 0 2.5px ${COLORS.blue}`,
          }}
        />
        <svg
          width={FOOT_MARK.size}
          height={FOOT_MARK.size}
          viewBox="0 0 24 24"
          style={{ position: "absolute", left: 0, top: (height - FOOT_MARK.size) / 2, display: "block" }}
        >
          <rect x="4" y="2" width="16" height="20" rx="3.5" fill={COLORS.blue} />
          <path d="M 8 8 H 16 M 8 12 H 16 M 8 16 H 13" stroke={COLORS.white} strokeWidth="1.8" strokeLinecap="round" />
        </svg>
      </div>
    </div>
  );
};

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
          lineHeight: "27px",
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
export const SourceCard: FC<{
  readonly kind: SourceKind;
  /** 0 to 1 blue wash per `RECORD_SOURCES` entry, lit as that record leaves. */
  readonly picked?: readonly number[];
}> = ({ kind, picked = [] }) => (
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
    {RECORD_SOURCES.map((record, i) => {
      const lit = record.kind === kind ? (picked[i] ?? 0) : 0;
      return lit > 0 ? (
        <div
          key={record.author}
          style={{
            position: "absolute",
            left: 12,
            right: 12,
            top: record.rowTop,
            height: record.rowHeight,
            borderRadius: 8,
            background: "rgba(37, 99, 235, 0.14)",
            opacity: lit,
          }}
        />
      ) : null;
    })}
    {kind === "covidence" ? (
      <CsvBody header={["Title, Authors, Year,", "Covidence #"]} withId />
    ) : null}
    {kind === "rayyan" ? <CsvBody header={["title, authors, year"]} withId={false} /> : null}
    {kind === "ris" ? <RisBody /> : null}
    {kind === "folder" ? <FolderBack /> : null}
  </div>
);
