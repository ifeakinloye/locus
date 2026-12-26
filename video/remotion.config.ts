/**
 * CLI and Studio settings. These do not apply to the Node rendering APIs.
 *
 * Resolution, frame rate and duration belong to the composition, not here: see
 * `src/lib/video.ts` (1920x1080, 60fps). `Config.override*` is deliberately unused,
 * because it would also resize every other composition and still.
 */
import { Config } from "@remotion/cli/config";

Config.setEntryPoint("src/index.ts");

// Lossless intermediate frames keep text and hairline UI crisp before H.264 encoding.
Config.setVideoImageFormat("png");
Config.setStillImageFormat("png");

// High-quality master. Platform-specific versions are encoded from this file.
Config.setCodec("h264");
Config.setCrf(16);
Config.setX264Preset("slow");
Config.setPixelFormat("yuv420p");
Config.setColorSpace("bt709");

// GPU compositing for shadows, blur and 3D tilt on macOS.
Config.setChromiumOpenGlRenderer("angle");

// Keep MacBook Pro responsive alongside sibling overnight threads.
Config.setConcurrency(3);
Config.setCachingEnabled(true);
Config.setOverwriteOutput(true);
