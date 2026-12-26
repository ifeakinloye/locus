import type { FC } from "react";

/**
 * Exact SVG layers extracted from `public/brand/locus-icon.svg` (1024×1024 viewBox)
 * so the squircle tile, white L pocket, and blue page can separate and recombine in true 3D.
 */

export const IconTileSvg: FC<{ readonly size: number; readonly idPrefix?: string }> = ({
  size,
  idPrefix = "t",
}) => (
  <svg width={size} height={size} viewBox="0 0 1024 1024" style={{ display: "block", overflow: "visible" }}>
    <defs>
      <path
        id={`${idPrefix}-sq`}
        d="M 348.00 100.00 L 676.00 100.00 C 804.00 100.00 838.00 122.00 870.00 154.00 C 902.00 186.00 924.00 220.00 924.00 348.00 L 924.00 676.00 C 924.00 804.00 902.00 838.00 870.00 870.00 C 838.00 902.00 804.00 924.00 676.00 924.00 L 348.00 924.00 C 220.00 924.00 186.00 902.00 154.00 870.00 C 122.00 838.00 100.00 804.00 100.00 676.00 L 100.00 348.00 C 100.00 220.00 122.00 186.00 154.00 154.00 C 186.00 122.00 220.00 100.00 348.00 100.00 Z"
      />
      <path
        id={`${idPrefix}-sq-in`}
        d="M 348.80 102.00 L 675.20 102.00 C 802.58 102.00 836.42 123.89 868.26 155.74 C 900.11 187.58 922.00 221.42 922.00 348.80 L 922.00 675.20 C 922.00 802.58 900.11 836.42 868.26 868.26 C 836.42 900.11 802.58 922.00 675.20 922.00 L 348.80 922.00 C 221.42 922.00 187.58 900.11 155.74 868.26 C 123.89 836.42 102.00 802.58 102.00 675.20 L 102.00 348.80 C 102.00 221.42 123.89 187.58 155.74 155.74 C 187.58 123.89 221.42 102.00 348.80 102.00 Z"
      />
      <clipPath id={`${idPrefix}-clip`}>
        <use href={`#${idPrefix}-sq`} />
      </clipPath>
      <filter id={`${idPrefix}-blur`} x="-16%" y="-12%" width="132%" height="136%">
        <feGaussianBlur stdDeviation="20" />
      </filter>
      <linearGradient id={`${idPrefix}-bg`} x1="120" y1="100" x2="900" y2="924" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#202633" />
        <stop offset="50%" stopColor="#161B25" />
        <stop offset="100%" stopColor="#0E121A" />
      </linearGradient>
      <radialGradient id={`${idPrefix}-spec`} cx="270" cy="190" r="560" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.11" />
        <stop offset="48%" stopColor="#FFFFFF" stopOpacity="0.035" />
        <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
      </radialGradient>
      <radialGradient id={`${idPrefix}-caust`} cx="638" cy="430" r="290" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#3B82F6" stopOpacity="0.26" />
        <stop offset="52%" stopColor="#2563EB" stopOpacity="0.10" />
        <stop offset="100%" stopColor="#2563EB" stopOpacity="0" />
      </radialGradient>
      <linearGradient id={`${idPrefix}-rim`} x1="140" y1="120" x2="880" y2="900" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.34" />
        <stop offset="28%" stopColor="#FFFFFF" stopOpacity="0.09" />
        <stop offset="68%" stopColor="#FFFFFF" stopOpacity="0.025" />
        <stop offset="100%" stopColor="#BFDBFE" stopOpacity="0.16" />
      </linearGradient>
    </defs>

    <use href={`#${idPrefix}-sq`} transform="translate(0 16)" fill="#000000" fillOpacity="0.34" filter={`url(#${idPrefix}-blur)`} />
    <use href={`#${idPrefix}-sq`} fill={`url(#${idPrefix}-bg)`} />
    <g clipPath={`url(#${idPrefix}-clip)`}>
      <rect x="100" y="100" width="824" height="824" fill={`url(#${idPrefix}-spec)`} />
      <rect x="100" y="100" width="824" height="824" fill={`url(#${idPrefix}-caust)`} />
      <use href={`#${idPrefix}-sq-in`} fill="none" stroke={`url(#${idPrefix}-rim)`} strokeWidth="3" />
      <use href={`#${idPrefix}-sq-in`} fill="none" stroke="#FFFFFF" strokeOpacity="0.035" strokeWidth="8" />
    </g>
  </svg>
);

export const IconLSvg: FC<{ readonly size: number; readonly idPrefix?: string }> = ({
  size,
  idPrefix = "l",
}) => (
  <svg width={size} height={size} viewBox="0 0 1024 1024" style={{ display: "block", overflow: "visible" }}>
    <defs>
      <path
        id={`${idPrefix}-shape`}
        d="M 300 268 H 364 Q 396 268 396 300 V 604 Q 396 628 420 628 H 724 Q 756 628 756 660 V 724 Q 756 756 724 756 H 316 Q 268 756 268 708 V 300 Q 268 268 300 268 Z"
      />
      <clipPath id={`${idPrefix}-clip`}>
        <use href={`#${idPrefix}-shape`} />
      </clipPath>
      <filter id={`${idPrefix}-blur`} x="-16%" y="-12%" width="132%" height="136%">
        <feGaussianBlur stdDeviation="16" />
      </filter>
      <linearGradient id={`${idPrefix}-fill`} x1="268" y1="268" x2="720" y2="756" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.98" />
        <stop offset="52%" stopColor="#EEF2F7" stopOpacity="0.94" />
        <stop offset="100%" stopColor="#CBD5E1" stopOpacity="0.88" />
      </linearGradient>
      <linearGradient id={`${idPrefix}-rim`} x1="268" y1="268" x2="756" y2="756" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.92" />
        <stop offset="42%" stopColor="#FFFFFF" stopOpacity="0.24" />
        <stop offset="100%" stopColor="#0F172A" stopOpacity="0.14" />
      </linearGradient>
    </defs>

    <use href={`#${idPrefix}-shape`} transform="translate(0 14)" fill="#020617" fillOpacity="0.46" filter={`url(#${idPrefix}-blur)`} />
    <use href={`#${idPrefix}-shape`} fill={`url(#${idPrefix}-fill)`} />
    <g clipPath={`url(#${idPrefix}-clip)`}>
      <use href={`#${idPrefix}-shape`} fill="none" stroke={`url(#${idPrefix}-rim)`} strokeWidth="7" />
    </g>
  </svg>
);

export const IconPageSvg: FC<{ readonly size: number; readonly idPrefix?: string }> = ({
  size,
  idPrefix = "p",
}) => (
  <svg width={size} height={size} viewBox="0 0 1024 1024" style={{ display: "block", overflow: "visible" }}>
    <defs>
      <clipPath id={`${idPrefix}-clip`}>
        <rect x="520" y="268" width="236" height="290" rx="42" />
      </clipPath>
      <filter id={`${idPrefix}-blur`} x="-26%" y="-20%" width="152%" height="156%">
        <feGaussianBlur stdDeviation="18" />
      </filter>
      <linearGradient id={`${idPrefix}-fill`} x1="520" y1="268" x2="756" y2="558" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#60A5FA" stopOpacity="0.96" />
        <stop offset="50%" stopColor="#3B82F6" stopOpacity="0.95" />
        <stop offset="100%" stopColor="#1D4ED8" stopOpacity="0.97" />
      </linearGradient>
      <linearGradient id={`${idPrefix}-sheen`} x1="520" y1="268" x2="700" y2="480" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.22" />
        <stop offset="55%" stopColor="#FFFFFF" stopOpacity="0.05" />
        <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
      </linearGradient>
      <linearGradient id={`${idPrefix}-rim`} x1="520" y1="268" x2="756" y2="558" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#EFF6FF" stopOpacity="0.84" />
        <stop offset="36%" stopColor="#BFDBFE" stopOpacity="0.28" />
        <stop offset="72%" stopColor="#60A5FA" stopOpacity="0.10" />
        <stop offset="100%" stopColor="#BFDBFE" stopOpacity="0.42" />
      </linearGradient>
    </defs>

    <rect x="520" y="284" width="236" height="290" rx="42" fill="#020A1E" fillOpacity="0.50" filter={`url(#${idPrefix}-blur)`} />
    <rect x="520" y="268" width="236" height="290" rx="42" fill={`url(#${idPrefix}-fill)`} />
    <g clipPath={`url(#${idPrefix}-clip)`}>
      <path d="M 500 250 H 780 L 700 430 C 625 450 555 462 500 470 Z" fill={`url(#${idPrefix}-sheen)`} />
      <rect x="560" y="328" width="96" height="28" rx="14" fill="#FFFFFF" fillOpacity="0.98" />
      <rect x="560" y="398" width="156" height="28" rx="14" fill="#FFFFFF" fillOpacity="0.96" />
      <rect x="560" y="468" width="124" height="28" rx="14" fill="#FFFFFF" fillOpacity="0.92" />
      <rect x="522" y="270" width="232" height="286" rx="40" fill="none" stroke={`url(#${idPrefix}-rim)`} strokeWidth="3.5" />
    </g>
  </svg>
);
