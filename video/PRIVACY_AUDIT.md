# Locus Launch Video (v7) — Privacy & Data Hygiene Audit

**Status:** PASS (100% Clean)  
**Scope:** All synthetic HiDPI plates (`video/public/plates/` and `video/public/plates/v7/`), capture flows (`video/scripts/flows/`), Remotion v7 source (`video/src/`), 32-frame contact sheet (`video/qa-frames/contact-sheet.png`), and final rendered masters (`video/out/locus-launch-1080p60.mp4`, `video/out/locus-launch-x.mp4`).

## 1. Synthetic-Only Data Verification

Every real macOS application capture was executed inside an isolated temporary sandbox using the offscreen Metal driver (`.agents/skills/verify-locus/verify-locus`) against Locus's built-in synthetic datasets only:

- **Primary synthetic workspace:** `Adolescent Anxiety CBT` (generated deterministically by `crates/locus-core/src/demo.rs`)
  - Fictional papers shown: `Lindholm et al., 2024`, `Mendez et al., 2025`, `Bauer et al., 2023`, `Kowalski et al., 2024`, plus synthetic companion entries in the built-in 6-paper demo set.
- **Two-AI disagreement verdicts (`P14-two-ai.png`):** Drawn strictly from Locus's built-in synthetic tutorial disagreement panel, relabeled cleanly as `AI 1` / `AI 2` (never `"Screener"`).
- **Local models chooser (`P13-model-chooser.png`):** Captured with `LOCUS_SIMULATE_LOCAL=chooser,48gb` in a clean sandbox (no personal account or local file paths).

## 2. Explicit Exclusion Checks

Verified across all 2,880 rendered frames, the 32-frame QA contact sheet (`video/qa-frames/contact-sheet.png`), MP4 container metadata, and all source files in `video/src/` and `video/scripts/`:

- **Zero** real or private user papers.
- **Zero** private institutional folders, study titles, patient/clinical data, or institutional file paths.
- **Zero** personal emails, usernames, local `/Users/...` paths, API keys, or OAuth tokens.
- **Zero** live personal usage quotas or signed-in provider account identifiers.

## 3. Verification Sign-Off

- Visual inspection of every captured plate in `video/public/plates/` — **PASS**.
- Full 3fps motion playback inspection + 2,880-frame hitch/pop audit (`0` single-frame pop/blink candidates) — **PASS**.
- Audio headroom check on decoded `locus-launch-x.mp4` (`Peak -2.28 dBFS`, `RMS -18.74 dBFS`, `0` clipped samples) — **PASS**.
- Independent Creative Director review & privacy check — **PASS**.
