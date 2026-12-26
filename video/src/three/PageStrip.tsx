/**
 * The tall world PDF strip (page 1 + page 2) and the app chrome that sits behind it.
 *
 * Each page is ONE flattened leaf plane: its zoomed tiles, amber and clips are plain 2D
 * children, so nothing on a page can depth-fight and the parent `preserve-3d` never flattens.
 * Everything is placed in app-world coordinates (plate pixels) inside `AppWorld`.
 */
import type { FC } from "react";

import { HERO_PAGE_SHADOW, LINDHOLM, PageImage } from "../components/PaperCard";
import { ramp, smootherstep, type Pose } from "../lib/motion";
import { PAGE_STRIP_TILES, PLATE_FILES, REGIONS, type Box } from "../lib/plates";
import { COLORS, SHADOWS } from "../lib/tokens";
import { Plane } from "./Plane";

/** While the camera rests on page 2, page 1 and all chrome are far off screen and can go. */
export const CHROME_DROP_FRAME = 1640;

const { page1, tray, sidebar } = REGIONS;
const page2 = PAGE_STRIP_TILES.page2Top;

/** Outer corner radius of the app window, plate px. */
const WINDOW_RADIUS = 28;
/** Tray pixels tucked under the sidebar and the right panel so their shared edges never seam. */
const TRAY_TUCK = 8;

/** Right panel clip. `c = 1` is the loose criteria card, `c = 0` the full-height window panel. */
export const panelClip = (c: number): string => {
  const inner = (WINDOW_RADIUS * c).toFixed(3);
  return (
    `inset(${(456 * c).toFixed(3)}px 0px ${(700 * c).toFixed(3)}px 0px round ` +
    `${inner}px ${WINDOW_RADIUS}px ${WINDOW_RADIUS}px ${inner}px)`
  );
};

// ---------------------------------------------------------------------------
// App chrome (sidebar + tray), shared by B3 and B4
// ---------------------------------------------------------------------------

/**
 * `c` is how closed the app is: 1 hides the tray and sidebar behind the page, 0 is the flat
 * window. The sidebar opens like a book cover on its right edge.
 */
export const AppChrome: FC<{ readonly c: number }> = ({ c }) => {
  // Mount rule (c): at c = 1 the tray is fully covered by the page and the sidebar faces away.
  if (c >= 1) return null;

  const tuck = 6; // keeps the closed tray strictly inside the page's edge while tilted
  const side = ((TRAY_TUCK + 164 + tuck) * c).toFixed(3); // the crop is TRAY_TUCK wider each side
  // Arrives only once the window is all but closed up, so it always outlines a real edge.
  const windowShadow = 1 - smootherstep(Math.min(1, c / 0.06));

  return (
    <>
      {windowShadow > 0 ? (
        <Plane
          width={2880}
          height={1800}
          pose={{ x: 0, y: 0, z: -0.06 }}
          borderRadius={WINDOW_RADIUS}
          boxShadow={SHADOWS.windowFloating}
          opacity={0.5 * windowShadow}
        />
      ) : null}
      <Plane
        plateSrc={PLATE_FILES.p01}
        crop={{
          x: tray.x - TRAY_TUCK,
          y: 0,
          width: tray.width + 2 * TRAY_TUCK,
          height: tray.height,
        }}
        pose={{ x: tray.x - TRAY_TUCK, y: 0, z: -2 * c - 0.02 }}
        clipPath={
          `inset(${((140 + tuck) * c).toFixed(3)}px ${side}px ` +
          `${((4 + tuck) * c).toFixed(3)}px ${side}px)`
        }
      />
      <Plane
        plateSrc={PLATE_FILES.p01}
        crop={sidebar}
        pose={{ x: 200 * c, y: 0, z: -8 * c, ry: -180 * c }}
        transformOrigin={`${sidebar.width}px 0px`}
        borderRadius={`${WINDOW_RADIUS}px 0 0 ${WINDOW_RADIUS}px`}
        backfaceHidden
      />
    </>
  );
};

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

interface TileSpec {
  readonly src: string;
  readonly crop: Box;
  readonly scale: number;
  readonly worldX: number;
  readonly worldY: number;
}

/** A zoomed plate crop laid onto a page. `reveal` opens it left to right. */
const PageTile: FC<{
  readonly tile: TileSpec;
  readonly page: Box;
  readonly reveal?: number;
  readonly opacity?: number;
}> = ({ tile, page, reveal, opacity }) => (
  <Plane
    plateSrc={tile.src}
    crop={tile.crop}
    pose={{ x: tile.worldX - page.x, y: tile.worldY - page.y, scale: tile.scale }}
    {...(reveal === undefined
      ? {}
      : { clipPath: `inset(0 ${((1 - reveal) * 100).toFixed(4)}% 0 0)` })}
    {...(opacity === undefined ? {} : { opacity })}
  />
);

/** 0.25 px up: measured best fit against P01, so the sharp fade lands on identical glyphs. */
const PAGE1_SHARP: TileSpec = { ...PAGE_STRIP_TILES.page1Sharp, worldY: 450 };

/** The P07b crop starts on the app page's own rounded corner; step in past it. */
const PAGE2_TEXT: TileSpec = (() => {
  const { src, crop, scale, worldX, worldY } = PAGE_STRIP_TILES.page2Text;
  const step = 16;
  return {
    src,
    crop: { x: crop.x + step, y: crop.y + step, width: crop.width - step, height: crop.height - step },
    scale,
    worldX: worldX + step * scale,
    worldY: worldY + step * scale,
  };
})();

/** Lindholm page 1. Same pixels, radius and depth as B2's hero page at f732. */
export const Page1Sheet: FC<{
  /** Fade of the 160% tile over identical pixels. */
  readonly sharp?: number;
  /** 0 to 1 draw of the first quote. */
  readonly amber?: number;
}> = ({ sharp = 0, amber = 0 }) => (
  <Plane
    width={page1.width}
    height={page1.height}
    pose={{ x: page1.x, y: page1.y, z: 0.02 }}
    borderRadius={HERO_PAGE_SHADOW.borderRadius}
    background={COLORS.white}
  >
    {/* The pill-free base is used throughout: P01's pill only starts at world y 1670 and the
        frame never shows below 1669, so no swap is needed (and none scrolls past later). */}
    <PageImage plate={LINDHOLM.plate} />
    {sharp > 0 ? <PageTile tile={PAGE1_SHARP} page={page1} opacity={sharp} /> : null}
    {amber > 0 ? (
      <PageTile tile={PAGE_STRIP_TILES.quote1Amber} page={page1} reveal={amber} />
    ) : null}
  </Plane>
);

export interface Page2SheetProps {
  /** 0 to 1 draw of each amber line. Defaults to the finished f1716 state. */
  readonly amberLine1?: number;
  readonly amberLine2?: number;
  /** World pose of the top-left corner. Defaults to its place in the strip. */
  readonly pose?: Pose;
  readonly transformOrigin?: string;
  readonly backfaceHidden?: boolean;
  /** Resting shadow under the sheet. It is off screen for all of B4's f1590..1716 hold. */
  readonly shadowOpacity?: number;
}

/**
 * Lindholm page 2. With no props this is exactly the f1716 join state; B5 renders the same
 * component in the same `AppWorld` and then moves it with `pose`.
 */
export const Page2Sheet: FC<Page2SheetProps> = ({
  amberLine1 = 1,
  amberLine2 = 1,
  pose = { x: page2.x, y: page2.y, z: 0.02 },
  transformOrigin = "0 0",
  backfaceHidden = false,
  shadowOpacity = HERO_PAGE_SHADOW.opacity,
}) => (
  <>
    {shadowOpacity > 0 ? (
      <Plane
        width={page2.width}
        height={page2.height}
        pose={{ ...pose, z: (pose.z ?? 0) - 0.02 }}
        transformOrigin={transformOrigin}
        backfaceHidden={backfaceHidden}
        borderRadius={HERO_PAGE_SHADOW.borderRadius}
        boxShadow={HERO_PAGE_SHADOW.boxShadow}
        opacity={shadowOpacity}
      />
    ) : null}
    <Plane
      width={page2.width}
      height={page2.height}
      pose={pose}
      transformOrigin={transformOrigin}
      backfaceHidden={backfaceHidden}
      borderRadius={HERO_PAGE_SHADOW.borderRadius}
      background={COLORS.white}
    >
      <PageTile tile={PAGE2_TEXT} page={page2} />
      <PageTile tile={PAGE_STRIP_TILES.page2SharpClean} page={page2} />
      {amberLine1 > 0 ? (
        <PageTile tile={PAGE_STRIP_TILES.quote2Line1} page={page2} reveal={amberLine1} />
      ) : null}
      {amberLine2 > 0 ? (
        <PageTile tile={PAGE_STRIP_TILES.quote2Line2} page={page2} reveal={amberLine2} />
      ) : null}
    </Plane>
  </>
);

/** The app's own canvas color between two pages, measured from P07b. */
const PAGE_GAP_COLOR = "#EFEFF0";

/** The whole strip across B4 (f1036..1716). */
export const PageStrip: FC<{ readonly frame: number }> = ({ frame }) => (
  <>
    {/* Page 2 is below the frame until the f1520 scroll, so it mounts off screen. */}
    {frame >= 1446 ? (
      <>
        {frame < CHROME_DROP_FRAME ? (
          <Plane
            width={tray.width}
            height={64}
            pose={{ x: tray.x, y: 1796, z: -0.01 }}
            background={PAGE_GAP_COLOR}
          />
        ) : null}
        <Page2Sheet amberLine1={ramp(frame, 1584, 1620)} amberLine2={ramp(frame, 1616, 1628)} />
      </>
    ) : null}
    {/* Off screen from about f1565; dropped with the chrome. */}
    {frame < CHROME_DROP_FRAME ? (
      <Page1Sheet
        sharp={ramp(frame, 1384, 1400)}
        amber={ramp(frame, 1440, 1470)}
      />
    ) : null}
  </>
);
