# Locus Launch Video — Privacy & Data Hygiene Audit

**Status:** PASS (100% Clean)  
**Scope:** All 26 captured HiDPI plates (`video/public/plates/`), 40-frame exclusion sequence (`C01-exclude-000..039.png`), capture scripts (`video/scripts/flows/`), Remotion source (`video/src/`), contact sheet (`video/qa-frames/contact-sheet.png`), and rendered masters (`video/out/locus-launch-1080p60.mp4`, `video/out/locus-launch-x.mp4`).

## 1. Synthetic-Only Data Verification

Every real macOS application capture was executed inside an isolated temporary sandbox using the offscreen Metal driver (`.agents/skills/verify-locus/verify-locus`) against Locus's built-in synthetic datasets only:

- **Primary synthetic workspace:** `Adolescent Anxiety CBT` (generated deterministically by `crates/locus-core/src/demo.rs`)
  - Fictional papers shown: `Lindholm et al., 2024`, `Mendez et al., 2024`, `Bauer et al., 2023`, `Kowalski et al., 2024`, plus synthetic companion entries in the built-in 6-paper demo set.
- **Disagreement workspace (`P14-two-ai.png`):** Locus's built-in tutorial project (`"The AI models disagree"`).
- **Local models chooser (`P13-model-chooser.png`):** Captured with `LOCUS_SIMULATE_LOCAL=chooser,48gb` in a clean sandbox (no personal account or local file paths).
- **Settings Limits card (`ProviderTiles.tsx`):** Reconstructed cleanly in Remotion with generic representative values so zero personal API keys, account emails, or billing details were ever exposed.

## 2. Explicit Exclusion Checks

Verified across all 3,360 rendered frames, the 32-frame QA contact sheet (`video/qa-frames/contact-sheet.png`), and all source files in `video/src/` and `video/scripts/`:

- **Zero** real or private user papers.
- **Zero** private institutional folders, study titles, patient/clinical data, or institutional file paths.
- **Zero** personal emails, usernames, local `/Users/...` paths, API keys, or OAuth tokens.
- **Zero** live personal usage quotas or signed-in provider account identifiers.

## 3. Verification Sign-Off

- Visual inspection of every captured plate in `video/public/plates/` — **PASS**.
- Visual inspection of full 32-frame contact sheet (`video/qa-frames/contact-sheet.png`) and full-resolution 1080p QA stills — **PASS**.
- Independent Creative Director QA audit (full 56.0s video + stills + source grep) — **PASS**.
