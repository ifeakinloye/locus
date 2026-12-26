import { useLayoutEffect, useRef, type FC } from "react";
import { random, useCurrentFrame, useVideoConfig } from "remotion";

export interface FilmGrainProps {
  /** Keep low: grain costs bitrate and gets mangled by social re-encoding. */
  readonly opacity?: number;
  /**
   * Static grain (the default) reads as paper and compresses well. A number re-seeds the
   * pattern every that many frames for a film look.
   */
  readonly holdFrames?: number | null;
}

const TILE_SIZE = 256;

let cachedTile: HTMLCanvasElement | null = null;

/** Same triangular monochrome noise as the app's `grain_texture()`, from a fixed seed. */
function grainTile(): HTMLCanvasElement {
  if (cachedTile !== null) return cachedTile;

  const canvas = document.createElement("canvas");
  canvas.width = TILE_SIZE;
  canvas.height = TILE_SIZE;
  const context = canvas.getContext("2d");
  if (context === null) throw new Error("2D canvas is unavailable");

  let state = 0x9e3779b9;
  const nextByte = (): number => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return (state >>> 0) >>> 24;
  };

  const image = context.createImageData(TILE_SIZE, TILE_SIZE);
  for (let i = 0; i < image.data.length; i += 4) {
    const noise = nextByte() - nextByte();
    const value = noise >= 0 ? 255 : 0;
    image.data[i] = value;
    image.data[i + 1] = value;
    image.data[i + 2] = value;
    image.data[i + 3] = Math.floor((Math.abs(noise) * 180) / 255);
  }
  context.putImageData(image, 0, 0);

  cachedTile = canvas;
  return canvas;
}

/** Full-frame paper grain. Place last so it sits above the scene. */
export const FilmGrain: FC<FilmGrainProps> = ({ opacity = 0.06, holdFrames = null }) => {
  const frame = useCurrentFrame();
  const { width, height } = useVideoConfig();
  const ref = useRef<HTMLCanvasElement>(null);
  const seed = holdFrames === null ? 0 : Math.floor(frame / Math.max(1, holdFrames));

  // Layout effect: the canvas is painted before Remotion captures the frame.
  useLayoutEffect(() => {
    const context = ref.current?.getContext("2d");
    if (!context) return;
    const pattern = context.createPattern(grainTile(), "repeat");
    if (pattern === null) return;

    const offsetX = Math.floor(random(`grain-x-${seed}`) * TILE_SIZE);
    const offsetY = Math.floor(random(`grain-y-${seed}`) * TILE_SIZE);

    context.setTransform(1, 0, 0, 1, 0, 0);
    context.clearRect(0, 0, width, height);
    context.translate(-offsetX, -offsetY);
    context.fillStyle = pattern;
    context.fillRect(offsetX, offsetY, width, height);
  }, [seed, width, height]);

  return (
    <canvas
      ref={ref}
      width={width}
      height={height}
      style={{ position: "absolute", inset: 0, width, height, opacity, pointerEvents: "none" }}
    />
  );
};
