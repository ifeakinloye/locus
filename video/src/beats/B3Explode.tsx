/**
 * B3 · Explode, then fold open · global f732..1036 · Signature A.
 *
 * The highlighted phrases lift off the paper and magnify, each criterion draws a line to its
 * phrase, then everything drops back onto its own pixels while the app folds open around the page. Flat and identical to B2 at f732 and to B4 at f1036.
 */
import { Fragment, type FC } from "react";

import { popIn } from "../components/Cursor";
import { HERO_PAGE_SHADOW } from "../components/PaperCard";
import { appCameraAt } from "../lib/handoffs";
import { lerp, ramp, smootherstep } from "../lib/motion";
import { KEYWORD_FLAGS, PAGE_STRIP_TILES, PLATE_FILES, REGIONS, type Box } from "../lib/plates";
import { COLORS, SHADOWS } from "../lib/tokens";
import { AppWorld } from "../three/AppWorld";
import { Hairline3D, type Vec3 } from "../three/Hairline3D";
import { AppChrome, Page1Sheet, panelClip } from "../three/PageStrip";
import { Plane } from "../three/Plane";

const { page1, rightPanel } = REGIONS;

type FlagId = keyof typeof KEYWORD_FLAGS;

interface Phrase {
  readonly id: FlagId;
  readonly rim: string;
  /**
   * World center once lifted. The magnified cards would overlap over their own lines of text,
   * so they spread as they rise, in criteria order: no link crosses another or another phrase.
   */
  readonly cx: number;
  readonly cy: number;
}

const PHRASES: readonly Phrase[] = [
  { id: "red", rim: COLORS.redLight, cx: 1060, cy: 496 },
  { id: "green", rim: COLORS.greenLight, cx: 1335, cy: 618 },
  { id: "blue", rim: COLORS.blueSoft, cx: 975, cy: 784 },
];

const PHRASE_Z = 340;
const PHRASE_SCALE = 1.85;
/** White card around the lifted words, plate px before magnification. */
const PHRASE_PAD = { x: 14, y: 9 } as const;

/** Card box and pose of a phrase. At `e = 0` it is the bare flag on its own pixels. */
function phraseAt({ id, cx, cy }: Phrase, e: number, bump = 0) {
  const flag = KEYWORD_FLAGS[id];
  const width = flag.width + 2 * PHRASE_PAD.x * e;
  const height = flag.height + 2 * PHRASE_PAD.y * e;
  const scale = (1 + (PHRASE_SCALE - 1) * e) * (1 + 0.05 * bump);
  const centerX = lerp(flag.x + flag.width / 2, cx, e);
  const centerY = lerp(flag.y + flag.height / 2, cy, e);
  return {
    width,
    height,
    pose: { x: centerX - width / 2, y: centerY - height / 2, z: PHRASE_Z * e + 0.04, scale },
    right: centerX + (width / 2) * scale,
    centerY,
  };
}

/** The same words in the app's 160% capture, so the magnified text is never upsampled. */
const sharpCrop = (flag: Box): Box => {
  const tile = PAGE_STRIP_TILES.page1Sharp;
  return {
    x: tile.crop.x + (flag.x - tile.worldX) / tile.scale,
    // World y 450: the measured best fit `PageStrip` uses for this tile.
    y: tile.crop.y + (flag.y - 450) / tile.scale,
    width: flag.width / tile.scale,
    height: flag.height / tile.scale,
  };
};

/** One highlighted phrase, lifted off the page and magnified on its own white card. */
const PhraseCard: FC<{ readonly phrase: Phrase; readonly e: number; readonly link: number; readonly bump: number }> = ({
  phrase,
  e,
  link,
  bump,
}) => {
  const flag = KEYWORD_FLAGS[phrase.id];
  const { width, height, pose } = phraseAt(phrase, e, bump);
  const inset = { x: PHRASE_PAD.x * e, y: PHRASE_PAD.y * e };
  const radius = 6 + 4 * e;

  return (
    <Plane
      width={width}
      height={height}
      pose={pose}
      transformOrigin="50% 50%"
      borderRadius={radius}
      background={COLORS.white}
      boxShadow={
        `0 2px 5px rgba(13, 16, 22, ${(0.1 * e).toFixed(4)}), ` +
        `0 10px 24px rgba(13, 16, 22, ${(0.18 * e).toFixed(4)})`
      }
    >
      <Plane plateSrc={PLATE_FILES.p01} crop={flag} pose={inset} />
      {/* Fades in over identical glyphs, just off the page. */}
      <Plane
        plateSrc={PAGE_STRIP_TILES.page1Sharp.src}
        crop={sharpCrop(flag)}
        width={flag.width}
        height={flag.height}
        pose={inset}
        opacity={smootherstep(Math.min(1, e / 0.2))}
      />
      <div
        style={{
          position: "absolute",
          inset: 0,
          borderRadius: radius,
          boxShadow: `inset 0 0 0 ${(2 + 1.6 * Math.max(0, bump)).toFixed(3)}px ${phrase.rim}`,
          opacity: e * (0.45 + 0.55 * link),
        }}
      />
    </Plane>
  );
};

/**
 * Criteria rows (panel-local) and the phrase each one meets. Lines leave from just outside the
 * panel's left edge and just behind it: they run backwards in depth.
 */
const LINKS = [
  { id: "population", rowY: 501, box: { y: 466, height: 146 }, phrase: PHRASES[0], draw: 836 },
  { id: "rct", rowY: 667, box: { y: 630, height: 148 }, phrase: PHRASES[1], draw: 852 },
] as const;
const DRAW_FRAMES = 24;
const DOT = 16;

const AnchorDot: FC<{ readonly at: Vec3; readonly color: string; readonly u: number }> = ({
  at,
  color,
  u,
}) =>
  u > 0 ? (
    <Plane
      width={DOT}
      height={DOT}
      pose={{ x: at.x - DOT / 2, y: at.y - DOT / 2, z: at.z, scale: u }}
      transformOrigin="50% 50%"
      borderRadius={DOT / 2}
      background={color}
    />
  ) : null;

/** One ring off the phrase's edge as its dot lands. */
const LandingRing: FC<{ readonly at: Vec3; readonly color: string; readonly u: number }> = ({ at, color, u }) => {
  if (u <= 0 || u >= 1) return null;
  const size = 120;
  return (
    <Plane
      width={size}
      height={size}
      pose={{ x: at.x - size / 2, y: at.y - size / 2, z: at.z + 1 }}
      transformOrigin="50% 50%"
      opacity={0.85 * (1 - u)}
    >
      <svg width={size} height={size} style={{ display: "block" }}>
        <circle cx={size / 2} cy={size / 2} r={9 + 46 * u} fill="none" stroke={color} strokeWidth={5 - 3.8 * u} />
      </svg>
    </Plane>
  );
};

export const B3Explode: FC<{ readonly frame: number }> = ({ frame }) => {
  // Four separate controls. Merging any two makes the closed window flash at f732.
  const flatten = ramp(frame, 936, 1024);
  /** Keyword phrase lift and magnification. */
  const e = ramp(frame, 744, 828) - flatten;
  /** Criteria panel swinging out from behind the page. */
  const fold = 1 - ramp(frame, 744, 804);
  /** Criteria panel floating forward. */
  const out = ramp(frame, 776, 828) - flatten;
  /** How closed the app is. At 1 only the paper shows. */
  const c = 1 - flatten;

  const panel = {
    x: rightPanel.x - 164 * c - 396 * out,
    y: -60 * out,
    z: 620 * out - 6 * fold + 0.06,
    ry: 180 * fold,
  };

  const letGo = 1 - ramp(frame, 916, 936);
  const links = LINKS.flatMap(({ phrase, draw, ...link }) => {
    if (!phrase) return [];
    const land = draw + DRAW_FRAMES;
    // The phrase takes the hit: one push that rings down as the dot lands on its edge.
    const bump = frame < land ? 0 : Math.sin((2 * Math.PI * (frame - land)) / 16) * Math.exp((land - frame) / 6);
    const card = phraseAt(phrase, e, bump * letGo);
    const from: Vec3 = { x: panel.x - 10, y: panel.y + link.rowY, z: panel.z - 8 };
    const to: Vec3 = { x: card.right, y: card.centerY, z: card.pose.z + 4 };
    const progress = ramp(frame, draw, land) * letGo;
    return {
      ...link,
      color: phrase.rim,
      phraseId: phrase.id,
      progress,
      bump: bump * letGo,
      /** The dot rides the tip of its line all the way across. */
      tip: { x: lerp(from.x, to.x, progress), y: lerp(from.y, to.y, progress), z: lerp(from.z, to.z, progress) } satisfies Vec3,
      tipScale: 0.8 * Math.min(1, progress * 10) + (frame < land ? 0 : 0.35 * popIn(frame, land - 1, 5, 14)) * letGo,
      wave: ramp(frame, land, land + 30, (t) => 1 - (1 - t) ** 3),
      /** The row lights first, then the phrase as the line reaches it. */
      row: ramp(frame, draw - 6, draw + 12) * letGo,
      hit: ramp(frame, draw + DRAW_FRAMES - 10, draw + DRAW_FRAMES) * letGo,
      pulse: Math.sin(Math.PI * ramp(frame, draw - 6, draw + 40)),
      from,
      to,
    };
  });

  return (
    <AppWorld camera={appCameraAt(frame)}>
      <AppChrome c={c} />

      {c > 0 ? (
        <Plane
          width={page1.width}
          height={page1.height}
          pose={{ x: page1.x, y: page1.y }}
          borderRadius={HERO_PAGE_SHADOW.borderRadius}
          boxShadow={HERO_PAGE_SHADOW.boxShadow}
          opacity={HERO_PAGE_SHADOW.opacity * c}
        />
      ) : null}
      <Page1Sheet />

      {/* The highlighted phrases. At e = 0 they sit on identical pixels, so they just unmount. */}
      {e > 0
        ? PHRASES.map((phrase) => (
            <PhraseCard
              key={phrase.id}
              phrase={phrase}
              e={e}
              link={links.find((link) => link.phraseId === phrase.id)?.hit ?? 0}
              bump={links.find((link) => link.phraseId === phrase.id)?.bump ?? 0}
            />
          ))
        : null}

      {/* Criteria panel. Hinged on its left edge, it first shows exactly edge-on. */}
      {out > 0 ? (
        <Plane
          width={rightPanel.width}
          height={rightPanel.height - (456 + 700) * c}
          pose={{ ...panel, y: panel.y + 456 * c, z: panel.z - 12 }}
          borderRadius={28}
          boxShadow={SHADOWS.windowFloating}
          backfaceHidden
          opacity={0.6 * out * c}
        />
      ) : null}
      {fold < 1 ? (
        <Plane
          plateSrc={PLATE_FILES.p01}
          crop={rightPanel}
          pose={panel}
          clipPath={panelClip(c)}
          backfaceHidden
        >
          {/* Painted on the panel itself, so the rims add no plane that could cut it. */}
          {links.map(({ id, box, color, row, pulse }) =>
            row > 0 ? (
              <div
                key={id}
                style={{
                  position: "absolute",
                  left: 12,
                  top: box.y,
                  width: rightPanel.width - 24,
                  height: box.height,
                  boxSizing: "border-box",
                  borderRadius: 18,
                  border: `3px solid ${color}`,
                  background: `${color}14`,
                  boxShadow: `inset 0 0 0 ${(5 * pulse).toFixed(3)}px ${color}38`,
                  opacity: row,
                }}
              />
            ) : null,
          )}
        </Plane>
      ) : null}

      {/*
        Each criterion reaches for its phrase. Mounted last: Chrome's BSP splits later planes by
        earlier ones, so a tilted line can never cut the card or a phrase.
      */}
      {links.map(({ id, from, to, tip, tipScale, wave, color, row }) => (
        <Fragment key={id}>
          <AnchorDot at={from} color={color} u={row} />
          <AnchorDot at={tip} color={color} u={tipScale} />
          <LandingRing at={to} color={color} u={wave} />
        </Fragment>
      ))}
      {links.map(({ id, from, to, color, progress }) => (
        <Hairline3D
          key={id}
          from={from}
          to={to}
          thickness={4.5}
          color={color}
          progress={progress}
        />
      ))}
    </AppWorld>
  );
};
