import type { FC } from "react";
import { Composition } from "remotion";

import "./lib/fonts";
import { LocusLaunch } from "./compositions/LocusLaunch";
import { VIDEO } from "./lib/video";

export const RemotionRoot: FC = () => (
  <Composition
    id={VIDEO.id}
    component={LocusLaunch}
    durationInFrames={VIDEO.durationInFrames}
    fps={VIDEO.fps}
    width={VIDEO.width}
    height={VIDEO.height}
  />
);
