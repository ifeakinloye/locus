import { useEffect, type FC } from "react";
import { AbsoluteFill, Audio, prefetch, staticFile, useCurrentFrame } from "remotion";

import { B1Intro } from "../beats/B1Intro";
import { B2Import } from "../beats/B2Import";
import { B3Explode } from "../beats/B3Explode";
import { B4Verify } from "../beats/B4Verify";
import { B5Judge } from "../beats/B5Judge";
import { B6YourAi } from "../beats/B6YourAi";
import { B7Export } from "../beats/B7Export";
import { CanvasBackdrop } from "../components/CanvasBackdrop";
import { FilmGrain } from "../components/FilmGrain";
import { Headline } from "../components/Headline";
import { ALL_V7_ASSETS } from "../lib/plates";
import { BEATS } from "../lib/timeline";
import { COLORS } from "../lib/tokens";
import { Stage } from "../three/Stage";

/**
 * Locus Product Launch Film (v7) — 48.0s (2880 frames @ 60fps, 1920×1080).
 *
 * "Follow one document": the blue page inside the Locus icon lifts out, becomes the headline
 * highlight, fans into import cards, becomes Lindholm's real PDF, separates into 3D evidence
 * layers while the app physically folds open around it, walks through 4 ascending criteria
 * verdicts into a continuous van Wijk & Nuij pan straight to the exact PDF quote, turns like
 * a page into blinded screening & two-AI comparison, flips into provider tiles & offline local
 * Apple Silicon models ("0 bytes"), wipes seamlessly to dark mode, deals out PRISMA/Covidence
 * exports, and tucks the papers right back behind the Locus icon's L pocket.
 *
 * Zero `<Sequence>` cuts for picture, zero animated `filter: blur`, zero landing snaps.
 */
export const LocusLaunch: FC = () => {
  const frame = useCurrentFrame();

  // Preload all plates and icon SVG once so Studio playback never flashes.
  useEffect(() => {
    const handles = ALL_V7_ASSETS.map((rel) => prefetch(staticFile(rel)));
    return () => {
      for (const h of handles) {
        h.free();
      }
    };
  }, []);

  return (
    <AbsoluteFill style={{ background: COLORS.paper }}>
      {/* Paper canvas sits OUTSIDE Stage so negative-Z planes (Mendez z=-160, B7 dark window z=-700) stay unobstructed */}
      <CanvasBackdrop appearance="light" washPair="amber-sage" />

      {/* Independent 48 kHz calming felt-piano & frame-locked ascending-chime SFX stems */}
      <Audio src={staticFile("audio/music-stem.wav")} volume={0.78} />
      <Audio src={staticFile("audio/sfx-stem.wav")} volume={0.86} />

      {/* Single root 3D perspective stage; each beat is a pure function of global `frame` */}
      <Stage>
        {frame >= BEATS.b1Intro.start && frame < BEATS.b1Intro.end ? <B1Intro frame={frame} /> : null}
        {frame >= BEATS.b2Import.start && frame < BEATS.b2Import.end ? <B2Import frame={frame} /> : null}
        {frame >= BEATS.b3Explode.start && frame < BEATS.b3Explode.end ? <B3Explode frame={frame} /> : null}
        {frame >= BEATS.b4Verify.start && frame < BEATS.b4Verify.end ? <B4Verify frame={frame} /> : null}
        {frame >= BEATS.b5Judge.start && frame < BEATS.b5Judge.end ? <B5Judge frame={frame} /> : null}
        {frame >= BEATS.b6YourAi.start && frame < BEATS.b6YourAi.end ? <B6YourAi frame={frame} /> : null}
        {frame >= BEATS.b7Export.start && frame < BEATS.b7Export.end ? <B7Export frame={frame} /> : null}
      </Stage>

      {/* Single authoritative Headline layer synced to timeline.ts */}
      <Headline frame={frame} />

      <FilmGrain opacity={0.028} />
    </AbsoluteFill>
  );
};
