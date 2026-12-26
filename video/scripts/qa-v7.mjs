#!/usr/bin/env node
/**
 * Render 32 labeled keyframes spanning all 7 beats of Locus v7 (2880 frames @ 60fps),
 * then build `qa-frames/contact-sheet.png` via Python Pillow.
 */
import { bundle } from "@remotion/bundler";
import { renderStill, selectComposition } from "@remotion/renderer";
import { execSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const outDir = path.join(rootDir, "qa-frames");

fs.mkdirSync(outDir, { recursive: true });
for (const f of fs.readdirSync(outDir)) {
  if (f.startsWith("qa_") && f.endsWith(".png")) {
    fs.unlinkSync(path.join(outDir, f));
  }
}

const KEYFRAMES = [
  // B1 Intro (0..300)
  { frame: 0, tag: "B1_00p0s_thumb" },
  { frame: 96, tag: "B1_01p6s_page_lift" },
  { frame: 144, tag: "B1_02p4s_h1_hold" },
  { frame: 248, tag: "B1_04p1s_h2_hold" },
  // B2 Import (300..732)
  { frame: 300, tag: "B2_05p0s_join_card" },
  { frame: 396, tag: "B2_06p6s_sources" },
  { frame: 492, tag: "B2_08p2s_folder_open" },
  { frame: 590, tag: "B2_09p8s_matched" },
  { frame: 702, tag: "B2_11p7s_lift" },
  // B3 Explode & Fold Open (732..1036)
  { frame: 732, tag: "B3_12p2s_join_page" },
  { frame: 876, tag: "B3_14p6s_exploded_3d" },
  { frame: 980, tag: "B3_16p3s_fold_open" },
  { frame: 1036, tag: "B4_17p3s_join_app" },
  // B4 Verify (1036..1716)
  { frame: 1120, tag: "B4_18p7s_click_analyze" },
  { frame: 1200, tag: "B4_20p0s_verdicts_mid" },
  { frame: 1326, tag: "B4_22p1s_suggestion" },
  { frame: 1368, tag: "B4_22p8s_click_p1" },
  { frame: 1408, tag: "B4_23p5s_flyto_pan" },
  { frame: 1488, tag: "B4_24p8s_quote_p1" },
  { frame: 1656, tag: "B4_27p6s_quote_p2" },
  // B5 Judge (1716..2112)
  { frame: 1786, tag: "B5_29p8s_page_turn" },
  { frame: 1852, tag: "B5_30p9s_blinded" },
  { frame: 1928, tag: "B5_32p1s_revealed" },
  { frame: 2056, tag: "B5_34p3s_two_ai_split" },
  // B6 Your AI & Wipe (2112..2520)
  { frame: 2200, tag: "B6_36p7s_provider_arc" },
  { frame: 2332, tag: "B6_38p9s_local_models" },
  { frame: 2426, tag: "B6_40p4s_0bytes_pullback" },
  { frame: 2478, tag: "B6_41p3s_dark_wipe" },
  // B7 Export, Tuck & End (2520..2880)
  { frame: 2592, tag: "B7_43p2s_export_fan" },
  { frame: 2684, tag: "B7_44p7s_tuck_pocket" },
  { frame: 2714, tag: "B7_45p2s_blue_flip" },
  { frame: 2820, tag: "B7_47p0s_end_card" },
];

const serveUrl = await bundle({
  entryPoint: path.join(rootDir, "src/index.ts"),
  onProgress: () => {},
});

const composition = await selectComposition({
  serveUrl,
  id: "LocusLaunch",
});

for (let i = 0; i < KEYFRAMES.length; i++) {
  const { frame, tag } = KEYFRAMES[i];
  const fileName = `qa_${String(i).padStart(2, "0")}_f${String(frame).padStart(4, "0")}_${tag}.png`;
  await renderStill({
    composition,
    serveUrl,
    frame,
    output: path.join(outDir, fileName),
    imageFormat: "png",
  });
}

console.log(`Rendered ${KEYFRAMES.length} v7 QA keyframes into ${outDir}`);
execSync("python3 scripts/build-contact-sheet.py", { cwd: rootDir, stdio: "inherit" });
