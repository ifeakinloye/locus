import type { FC } from "react";
import { AbsoluteFill, Audio, Sequence, staticFile } from "remotion";

import { CanvasBackdrop } from "../components/CanvasBackdrop";
import { FilmGrain } from "../components/FilmGrain";
import { COLORS } from "../lib/tokens";
import { Act1HookAndReveal } from "../scenes/Act1HookAndReveal";
import { Act2ProtocolAndSpeed } from "../scenes/Act2ProtocolAndSpeed";
import { Act3AscendingVerdicts } from "../scenes/Act3AscendingVerdicts";
import { Act4VerifiedQuotes } from "../scenes/Act4VerifiedQuotes";
import { Act5HumanDecision } from "../scenes/Act5HumanDecision";
import { Act6ProvidersAndLocal } from "../scenes/Act6ProvidersAndLocal";
import { Act7RigorAndExport } from "../scenes/Act7RigorAndExport";
import { Act8DarkWipeAndOutro } from "../scenes/Act8DarkWipeAndOutro";

/**
 * Locus Product Launch Film (v6 · Wave 2 Sign-Off) — 56.0s (3360 frames @ 60fps, 1920x1080).
 *
 * Persistent warm alabaster `<CanvasBackdrop>` sits cleanly behind Acts 1–7 so there are
 * ZERO black flashes and ZERO dead empty-canvas dips; adjacent sequences overlap smoothly
 * by 12–28 frames for unbroken spatial continuity across the entire 56-second film.
 */
export const LocusLaunch: FC = () => {
  return (
    <AbsoluteFill style={{ background: COLORS.paper }}>
      {/* Shared persistent warm studio canvas behind Acts 1–7 (eliminates black flashes completely!) */}
      <Sequence from={0} durationInFrames={3010} name="Persistent Light Canvas">
        <CanvasBackdrop appearance="light" washPair="amber-sage" />
      </Sequence>

      {/* Independent, 5-second-swappable calming felt-piano bed & frame-locked tactile SFX stems (with -1.2 dBTP headroom) */}
      <Audio src={staticFile("audio/music-stem.wav")} volume={0.78} />
      <Audio src={staticFile("audio/sfx-stem.wav")} volume={0.86} />

      <Sequence from={0} durationInFrames={424} name="Act 1 · Hook & Continuous Window Reveal">
        <Act1HookAndReveal />
      </Sequence>

      <Sequence from={408} durationInFrames={536} name="Act 2 · Protocol & Native Speed">
        <Act2ProtocolAndSpeed />
      </Sequence>

      <Sequence from={918} durationInFrames={522} name="Act 3 · Ascending Criteria Verdicts">
        <Act3AscendingVerdicts />
      </Sequence>

      <Sequence from={1424} durationInFrames={496} name="Act 4 · Verified Quotes Peak">
        <Act4VerifiedQuotes />
      </Sequence>

      <Sequence from={1908} durationInFrames={350} name="Act 5 · One-Key Human Decision">
        <Act5HumanDecision />
      </Sequence>

      <Sequence from={2230} durationInFrames={440} name="Act 6 · Providers & Local Mac">
        <Act6ProvidersAndLocal />
      </Sequence>

      <Sequence from={2658} durationInFrames={352} name="Act 7 · Rigor & PRISMA Export">
        <Act7RigorAndExport />
      </Sequence>

      <Sequence from={2998} durationInFrames={362} name="Act 8 · Dark Wipe & Outro">
        <Act8DarkWipeAndOutro />
      </Sequence>

      <FilmGrain opacity={0.028} />
    </AbsoluteFill>
  );
};
