import type { FC } from "react";

import { COLORS, FONTS, SHADOWS } from "../lib/tokens";

export type ProviderId = "claude" | "codex" | "antigravity" | "openrouter" | "local";

/** Official SVG marks directly matching `crates/locus-app/src/ui.rs`. */
export const ProviderGlyph: FC<{ readonly id: ProviderId; readonly size?: number }> = ({
  id,
  size = 64,
}) => {
  switch (id) {
    case "claude":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="#D97757">
          <path d="m4.714 15.956 4.718-2.647.079-.23-.079-.128h-.23l-.789-.048-2.696-.073-2.337-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.322.686.06 1.52.104 2.279.158 1.653.097 2.449.255h.389l.055-.158-.134-.097-.103-.097-2.356-1.596-2.55-1.688-1.336-.971-.723-.492-.364-.461-.158-1.008.656-.723.881.061.225.061.892.686 1.906 1.475 2.489 1.834.365.303.146-.103.018-.073-.164-.273-1.354-2.447-1.445-2.489-.644-1.032-.17-.619a3 3 0 0 1-.103-.729L6.283.134 6.696 0l.996.134.419.364.619 1.415 1.002 2.228 1.555 3.03.455.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.079-.76.377-.911.747-.492.583.28.48.686-.067.443-.285 1.851-.559 2.902-.364 1.943h.213l.242-.243.984-1.305 1.652-2.064.728-.82.85-.904.547-.431h1.032l.759 1.129-.34 1.166-1.063 1.348-.88 1.142-1.263 1.7-.79 1.36.073.11.188-.019 2.854-.607 1.542-.279 1.84-.316.832.389.091.395-.328.808-1.967.486-2.307.461-3.437.814-.042.03.048.061 1.549.146.662.036h1.621l3.018.225.789.522.474.638-.079.486-1.215.619-1.639-.388-3.825-.911-1.312-.328h-.182v.109l1.093 1.069 2.004 1.809 2.508 2.332.127.577-.322.455-.34-.048-2.204-1.658-.85-.747-1.925-1.621h-.128v.17l.444.649 2.343 3.522.121 1.081-.17.352-.607.213-.668-.122-1.372-1.924-1.415-2.168-1.142-1.943-.139.079-.674 7.256-.316.37-.729.279-.607-.461-.322-.747.322-1.475.388-1.925.316-1.53.285-1.9.17-.632-.012-.042-.14.018-1.433 1.967-2.179 2.945-1.724 1.845-.413.164-.717-.37.067-.662.401-.589 2.386-3.036 1.439-1.882.929-1.087-.006-.158h-.055l-6.332 4.117-1.129.146-.486-.455.061-.747.23-.243 1.907-1.312Z" />
        </svg>
      );
    case "codex":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24" fill="#111318">
          <path d="M22.282 9.821a5.985 5.985 0 0 0-.516-4.91 6.046 6.046 0 0 0-6.51-2.9A6.065 6.065 0 0 0 4.981 4.18a5.985 5.985 0 0 0-3.998 2.9 6.046 6.046 0 0 0 .743 7.097 5.98 5.98 0 0 0 .51 4.911 6.051 6.051 0 0 0 6.515 2.9A5.985 5.985 0 0 0 13.26 24a6.056 6.056 0 0 0 5.772-4.206 5.99 5.99 0 0 0 3.997-2.9 6.056 6.056 0 0 0-.747-7.073zM13.26 22.43a4.476 4.476 0 0 1-2.876-1.04l.141-.081 4.779-2.758a.795.795 0 0 0 .392-.681v-6.737l2.02 1.168a.071.071 0 0 1 .038.052v5.583a4.504 4.504 0 0 1-4.494 4.494zM3.6 18.304a4.47 4.47 0 0 1-.535-3.014l.142.085 4.783 2.759a.771.771 0 0 0 .78 0l5.843-3.369v2.332a.08.08 0 0 1-.033.062L9.74 19.95a4.5 4.5 0 0 1-6.14-1.646zM2.34 7.896a4.485 4.485 0 0 1 2.366-1.973V11.6a.766.766 0 0 0 .388.676l5.815 3.355-2.02 1.168a.076.076 0 0 1-.071 0l-4.83-2.786A4.504 4.504 0 0 1 2.34 7.896zm16.597 3.855l-5.833-3.387L15.119 7.2a.076.076 0 0 1 .071 0l4.83 2.791a4.494 4.494 0 0 1-.676 8.105v-5.678a.79.79 0 0 0-.407-.667zm2.01-3.023l-.141-.085-4.774-2.782a.776.776 0 0 0-.785 0L9.409 9.23V6.897a.066.066 0 0 1 .028-.061l4.83-2.787a4.5 4.5 0 0 1 6.68 4.66zm-12.64 4.135l-2.02-1.164a.08.08 0 0 1-.038-.057V6.075a4.5 4.5 0 0 1 7.375-3.453l-.142.08L8.704 5.46a.795.795 0 0 0-.393.681zm1.097-2.365l2.602-1.5 2.607 1.5v2.999l-2.597 1.5-2.607-1.5Z" />
        </svg>
      );
    case "antigravity":
      return (
        <svg width={size} height={size} viewBox="0 0 24 24">
          <defs>
            <linearGradient id="ag-grad" x1="3" y1="20" x2="18" y2="3" gradientUnits="userSpaceOnUse">
              <stop offset="0%" stopColor="#3B82F6" />
              <stop offset="45%" stopColor="#34A853" />
              <stop offset="76%" stopColor="#FBBC04" />
              <stop offset="100%" stopColor="#EA4335" />
            </linearGradient>
          </defs>
          <path
            d="M12 2.55C14.88 2.55 15.85 5.58 16.8 8.24C17.76 10.93 18.25 15.92 21.54 19.63C23.03 21.26 20.87 21.4 20.03 20.58C15.98 17.92 15.87 12.36 12 12.55C8.13 12.36 8.02 17.92 3.97 20.58C3.13 21.4 0.97 21.26 2.46 19.63C5.75 15.92 6.24 10.93 7.2 8.24C8.15 5.58 9.12 2.55 12 2.55Z"
            fill="url(#ag-grad)"
          />
        </svg>
      );
    case "openrouter":
      return (
        <svg
          width={size}
          height={size}
          viewBox="0 0 24 24"
          fill="none"
          stroke="#111318"
          strokeWidth="2.1"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M3 12h4.2c3.8 0 4.6-6 9.3-6H21" />
          <path d="M7.2 12c3.8 0 4.6 6 9.3 6H21" />
          <path d="m18 3 3 3-3 3" />
          <path d="m18 15 3 3-3 3" />
        </svg>
      );
    case "local":
      return (
        <svg
          width={size}
          height={size}
          viewBox="0 0 24 24"
          fill="none"
          stroke={COLORS.blue}
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <rect width="20" height="14" x="2" y="3" rx="2" />
          <path d="M8 21h8" />
          <path d="M12 17v4" />
        </svg>
      );
  }
};

/** Rebuilt "Usage and limits" card mirroring Locus's Settings layout, explicitly labeled "Sample values". */
export const LimitsSampleCard: FC<{
  readonly fillProgress: number;
  readonly opacity: number;
  readonly translateY: number;
}> = ({ fillProgress, opacity, translateY }) => {
  const sessionPct = Math.round(62 * fillProgress);
  const weeklyPct = Math.round(81 * fillProgress);

  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        gap: 12,
        opacity,
        transform: `translateY(${translateY.toFixed(2)}px)`,
      }}
    >
      <div
        style={{
          width: 820,
          padding: "28px 34px",
          borderRadius: 20,
          background: COLORS.white,
          border: "1px solid rgba(10, 10, 11, 0.08)",
          boxShadow: SHADOWS.popover,
          fontFamily: FONTS.ui,
          boxSizing: "border-box",
        }}
      >
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            marginBottom: 24,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 14 }}>
            <ProviderGlyph id="codex" size={30} />
            <span style={{ fontSize: 30, fontWeight: 600, color: COLORS.ink, letterSpacing: "-0.015em" }}>
              Codex (ChatGPT)
            </span>
          </div>
          <span
            style={{
              fontSize: 24,
              fontWeight: 600,
              color: COLORS.inkSoft,
              background: "rgba(10, 10, 11, 0.06)",
              padding: "5px 14px",
              borderRadius: 999,
            }}
          >
            Plus
          </span>
        </div>

        {/* Session row */}
        <LimitRow label="Session" pct={sessionPct} tickPct={45} remaining="2h 14m" />
        <div style={{ height: 18 }} />
        {/* Weekly row */}
        <LimitRow label="Weekly" pct={weeklyPct} tickPct={61} remaining="4d 6h" />
      </div>

      <div
        style={{
          fontFamily: FONTS.ui,
          fontSize: 24,
          fontWeight: 500,
          color: COLORS.inkFaint,
          letterSpacing: "0.005em",
        }}
      >
        Live usage and limits in Settings
      </div>
    </div>
  );
};

const LimitRow: FC<{
  readonly label: string;
  readonly pct: number;
  readonly tickPct: number;
  readonly remaining: string;
}> = ({ label, pct, tickPct, remaining }) => (
  <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "baseline" }}>
      <div style={{ display: "flex", gap: 14, alignItems: "baseline" }}>
        <span style={{ fontSize: 26, fontWeight: 600, color: COLORS.ink }}>{label}</span>
        <span
          style={{
            fontSize: 25,
            fontWeight: 500,
            color: COLORS.inkSoft,
            fontVariantNumeric: "tabular-nums",
          }}
        >
          {`${pct}% left`}
        </span>
      </div>
      <span
        style={{
          fontSize: 24,
          fontWeight: 500,
          color: COLORS.inkFaint,
          fontVariantNumeric: "tabular-nums",
        }}
      >
        {`Resets in ${remaining}`}
      </span>
    </div>
    <div
      style={{
        position: "relative",
        height: 12,
        borderRadius: 999,
        background: "rgba(10, 10, 11, 0.08)",
        overflow: "visible",
      }}
    >
      <div
        style={{
          width: `${pct}%`,
          height: "100%",
          borderRadius: 999,
          background: "#3F434B",
        }}
      />
      {/* Pacing tick mark */}
      <div
        style={{
          position: "absolute",
          left: `${tickPct}%`,
          top: -3,
          width: 2.5,
          height: 18,
          borderRadius: 2,
          background: "rgba(10, 10, 11, 0.45)",
        }}
      />
    </div>
  </div>
);
