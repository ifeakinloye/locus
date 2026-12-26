# Contributing to Locus

Thank you for contributing to Locus.

> **Data safety rule:** **Never commit or attach real study PDFs, patient data, `locus.db` files, or API keys** to pull requests, issues, tests, fixtures, or screenshots. Use the built-in demo workspace, synthetic PDFs, or redacted snippets instead.

## Prerequisites

All platforms require **Rust (stable)** with **edition 2024** support (`Cargo.toml`).

- **macOS (Apple Silicon `arm64`, macOS 14+):** Xcode Command Line Tools. To package `.dmg` releases or build the bundled `llama-server` helper, install `cmake` and `librsvg` (e.g., `brew install cmake librsvg`).
- **Windows (`x86_64`):** MSVC Rust toolchain and Visual Studio Build Tools.
- **Linux (`ubuntu-latest` CI dependencies):**
  ```sh
  sudo apt-get update && sudo apt-get install -y \
    pkg-config libdbus-1-dev libxkbcommon-dev libxkbcommon-x11-dev \
    libwayland-dev libvulkan-dev libfontconfig1-dev \
    libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
    libasound2-dev
  ```

## Build and Run

Run the desktop app from source:

```sh
cargo run -p locus-app --release
```

Use the built-in synthetic demo workspace (in-memory database, scripted chat, no real files or provider credentials required):

```sh
cargo run -p locus-app -- --demo
```

Skip onboarding in demo mode:

```sh
cargo run -p locus-app -- --demo --no-onboarding
```

## Tests

Run the full workspace test suite before opening a pull request:

```sh
cargo test --workspace
```

On platforms where you only want to verify the non-UI crates (matching the `core-tests` CI job):

```sh
cargo test -p locus-pdf -p locus-core -p locus-ai
```

## Headless UI Verification (macOS)

For changes that affect anything a user sees or interacts with (onboarding, Settings, Light/Dark mode, reader, sidebars, shortcuts, decisions, projects, import), run the headless verification skill at [`.agents/skills/verify-locus/`](.agents/skills/verify-locus/SKILL.md). It renders the real app offscreen via GPUI + Metal in an isolated temporary sandbox (separate `HOME`, `TMPDIR`, and database, with no keychain or provider access), drives real keyboard/mouse flows, and saves 2x PNG screenshots under `target/verify-locus/evidence/`.

```sh
V=.agents/skills/verify-locus/verify-locus
$V doctor
$V run onboarding
$V run workspace
$V cleanup
```

Open and visually inspect the generated PNGs in addition to checking the PASS status. Note that headless verification cannot prove platform-only behaviors such as Liquid Glass transparency/blur, native file pickers, macOS System appearance tracking, dictation, IME, or frame pacing.

## Pull Request Guidelines

- Keep changes focused and small; avoid mixing unrelated refactors with bug fixes or features.
- Update [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md) if you adapt external code, add a bundled helper, or introduce a dependency with notable license terms.
- Do not make unverified claims about behavior you did not test—list what was tested and note platform limitations clearly in the PR description.
- Double-check diffs before pushing to confirm no real study PDFs, patient data, `locus.db` files, or API keys are included.
