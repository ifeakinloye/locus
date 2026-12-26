#!/usr/bin/env node
/**
 * Fast, CPU-friendly keyframe sampler for the 56.0s (3360-frame) v3 Locus Launch Film.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { bundle } from "@remotion/bundler";
import { openBrowser, renderStill, selectComposition } from "@remotion/renderer";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const videoDir = path.resolve(__dirname, "..");
const outDir = path.join(videoDir, "qa-frames");
fs.mkdirSync(outDir, { recursive: true });

const KEYFRAMES = [
  { frame: 0, tag: "A1_00p0s_thumb" },
  { frame: 90, tag: "A1_01p5s_hook_hold" },
  { frame: 255, tag: "A1_04p3s_hero_win" },
  { frame: 345, tag: "A1_05p8s_hero_hold" },
  { frame: 510, tag: "A2_08p5s_protocol_fan" },
  { frame: 600, tag: "A2_10p0s_fan_hold" },
  { frame: 750, tag: "A2_12p5s_flip_mendez" },
  { frame: 810, tag: "A2_13p5s_flip_bauer" },
  { frame: 870, tag: "A2_14p5s_flip_lindholm" },
  { frame: 1005, tag: "A3_16p8s_verdict1" },
  { frame: 1125, tag: "A3_18p8s_verdict4" },
  { frame: 1230, tag: "A3_20p5s_suggestion" },
  { frame: 1376, tag: "A3_22p9s_click_p1" },
  { frame: 1520, tag: "A4_25p3s_quote_p1" },
  { frame: 1620, tag: "A4_27p0s_quote_p1_hold" },
  { frame: 1755, tag: "A4_29p3s_quote_p2" },
  { frame: 1850, tag: "A4_30p8s_quote_p2_hold" },
  { frame: 2010, tag: "A5_33p5s_decision_bar" },
  { frame: 2054, tag: "A5_34p2s_exclude_hit" },
  { frame: 2180, tag: "A5_36p3s_settled" },
  { frame: 2340, tag: "A6_39p0s_providers" },
  { frame: 2495, tag: "A6_41p6s_local_models" },
  { frame: 2610, tag: "A6_43p5s_0bytes" },
  { frame: 2745, tag: "A7_45p8s_two_ai" },
  { frame: 2795, tag: "A7_46p6s_two_ai_hold" },
  { frame: 2910, tag: "A7_48p5s_prisma_bundle" },
  { frame: 2965, tag: "A7_49p4s_prisma_hold" },
  { frame: 3020, tag: "A8_50p3s_light" },
  { frame: 3102, tag: "A8_51p7s_wipe_mid" },
  { frame: 3180, tag: "A8_53p0s_dark" },
  { frame: 3218, tag: "A8_53p6s_collapse" },
  { frame: 3300, tag: "A8_55p0s_outro_still" },
];

async function main() {
  const serveUrl = await bundle({
    entryPoint: path.join(videoDir, "src/index.ts"),
    publicDir: path.join(videoDir, "public"),
  });

  const browser = await openBrowser("chrome", {
    chromiumOptions: { gl: "angle" },
  });

  try {
    const composition = await selectComposition({
      serveUrl,
      id: "LocusLaunch",
      puppeteerInstance: browser,
    });

    for (const f of fs.readdirSync(outDir)) {
      if (f.startsWith("qa_") && f.endsWith(".png")) {
        fs.unlinkSync(path.join(outDir, f));
      }
    }

    for (let i = 0; i < KEYFRAMES.length; i++) {
      const { frame, tag } = KEYFRAMES[i];
      const fname = `qa_${String(i).padStart(2, "0")}_f${String(frame).padStart(4, "0")}_${tag}.png`;
      await renderStill({
        composition,
        serveUrl,
        frame,
        output: path.join(outDir, fname),
        imageFormat: "png",
        puppeteerInstance: browser,
      });
    }
    console.log(`Rendered ${KEYFRAMES.length} QA keyframes into ${outDir}`);
  } finally {
    await browser.close({ silent: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
