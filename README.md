<p align="center">
  <img src="assets/icon/locus-icon.svg" width="88" height="88" alt="Locus app icon" />
</p>

<h1 align="center">Locus</h1>

<p align="center">
  Native desktop app for systematic review full-text PDF screening, built in Rust with GPUI.
</p>

<p align="center">
  <a href="https://github.com/ifeakinloye/locus/releases/latest">Download</a>
  &nbsp;&middot;&nbsp;
  <a href="METHODS.md">Methods Guide</a>
  &nbsp;&middot;&nbsp;
  <a href="SECURITY.md">Security</a>
  &nbsp;&middot;&nbsp;
  <a href="CONTRIBUTING.md">Contributing</a>
  &nbsp;&middot;&nbsp;
  <a href="THIRD_PARTY_LICENSES.md">Third-Party Licenses</a>
  &nbsp;&middot;&nbsp;
  <a href="LICENSE">MIT License</a>
</p>

![Locus workspace showing paper list, highlighted PDF citations, and criterion assessments](assets/screenshots/locus-workspace.png)

> **Not for clinical use.** Locus is a research screening aid for systematic and scoping reviews. It is not a medical device and must not be used for clinical diagnosis, prognosis, or treatment decisions.

## What Locus does

Locus assists researchers screening full-text PDFs against structured eligibility criteria while anchoring AI citations to verifiable passages in the PDF text. A human reviewer makes every final Include, Exclude, or Unsure decision.

- **Protocol-driven screening.** Paste a review protocol to draft inclusion, exclusion, and multi-option criteria. Each AI assessment records verbatim citations verified against extracted PDF text and jumps directly to the highlighted passage on the page.
- **Interactive offline tutorial.** Includes three invented sample papers with saved AI results and scripted offline Q&A—covering quote verification, a planted AI mistake (real quote, wrong verdict), and a two-model disagreement—so new reviewers can practice without connecting a provider.
- **Two-AI comparison (`AI 1` / `AI 2`) and optional blinding.** Run a second AI model on the same paper to compare criterion-level verdicts and inspect disagreements, or enable per-project `"Hide AI until I decide"` blinding (shipped in `v1.0.0`) to record your own decision before revealing AI suggestions. Both AI slots assist a **single human reviewer**; this workflow is distinct from independent two-human dual screening. See [METHODS.md](METHODS.md).
- **Keyword flags and fast triage.** Highlight positive, negative, and neutral study terms across every PDF. Navigate papers, record Include, Exclude, or Unsure decisions, and undo changes with keyboard shortcuts.
- **Parallel PDF auto-formatting and library workflows.** Import Covidence CSV and RIS exports, extract metadata and rename managed PDFs in parallel, sort and search by author, title, journal, or year, and export project bundles (`decisions.csv`, `evidence.csv`, `protocol.md`, `criteria.json`), formatted PDFs, RIS/BibTeX citations, Covidence notes, and PRISMA 2020 exclusion summaries.
- **Local OCR and dictation on macOS.** Scanned PDFs run local Apple Vision OCR and persist recognized text in SQLite. Voice dictation runs locally through macOS Speech.

## Platforms

- **macOS Apple Silicon (`arm64`, macOS 14 or newer):** Full desktop app, bundled Vision OCR, Speech dictation, and built-in local `llama-server`.
- **Windows `x86_64` (portable ZIP, shipped in `v1.0.0`):** Native desktop app; built-in `llama-server` is Apple Silicon only, so Windows uses Ollama, LM Studio, API providers, or CLI providers.
- **macOS Intel (`x86_64`):** Not supported.
- **Linux:** Core crates and GPUI app compile in CI (`ubuntu-latest`); release installers target macOS Apple Silicon and Windows `x86_64`.

## Privacy and providers

Your PDFs, screening notes, and SQLite database (`locus.db`, with daily rolling backups in `backups/`) stay on your device. Locus sends data over the network only when you run an external AI provider or opt into online metadata lookup:

- **PDF metadata formatting defaults to Offline only.** Offline mode extracts metadata locally from the PDF without network requests. If you opt in to **Online** lookup in Settings, Locus sends extracted identifiers (DOI, PMID, PMCID, publisher IDs)—or, when no identifier is found, the **paper title and publication year**—to Crossref, PubMed/PMC, and OpenAlex. PDFs never leave your device during metadata lookup.
- **Local models on Apple Silicon.** Download a pinned, SHA-256-verified GGUF model from the built-in catalog to run on-device via `llama-server` (or connect Ollama, LM Studio, or another local loopback server) so papers never leave your computer. Models load on demand and unload when idle.
- **OpenRouter (API).** Sign in with OpenRouter (OAuth PKCE) or paste an API key stored in the OS keyring (`keyring` crate) for pay-as-you-go access to hosted models.
- **Direct API keys (shipped in `v1.0.0`).** Connect Anthropic, OpenAI, or Gemini API keys directly alongside OpenRouter (stored in the OS keyring via the `keyring` crate).
- **Existing CLI subscriptions.** Connect Claude Code, Codex (ChatGPT), or Antigravity (Gemini) using their official standalone CLIs; credentials remain managed by each CLI.

### CLI tool isolation

Locus confines CLI providers so untrusted PDF text can only invoke Locus's local loopback MCP screening tools (authenticated with a per-run bearer token):

- **Claude Code (`claude`) and Codex (`codex`):** Run in fresh empty temporary working directories with built-in shell, file, web, browser, and user MCP tools disabled (Codex also enforces read-only sandbox and `approvalPolicy: "never"`, declining server-initiated approvals).
- **Antigravity (`agy`):** Because `agy` has no single flag to disable built-in tools and requires `--dangerously-skip-permissions` headlessly, Locus applies layered restrictions: a fresh temporary `HOME` (linking only `Library/Keychains` on macOS for sign-in), an MCP config containing only Locus's server, `--settings` deny rules blocking commands, file access, and URLs, a `PreToolUse` hook denying all non-Locus tools, and a turn abort if any other tool is reported as having run.

See [SECURITY.md](SECURITY.md) for full security scope and vulnerability reporting, and [METHODS.md](METHODS.md) for the complete data-flow table.

### Local model catalog and licenses

Each built-in catalog entry in `crates/locus-ai/src/builtin/catalog.rs` is pinned to an immutable repository revision and verified against SHA-256 checksums before use:

| Model family | Variants | License / terms |
| --- | --- | --- |
| **Qwen 3.5 / Qwen 4** | Qwen3.5 4B, Qwen3.5 9B, Qwen4 35B | Apache-2.0 |
| **Gemma 4** | Gemma 4 12B, Gemma 4 26B | Apache-2.0 |
| **MedGemma 2** | MedGemma 2 E4B, MedGemma 2 26B | [Google Health AI Developer Foundations Terms of Use](https://developers.google.com/health-ai-developer-foundations/terms) (click-through required before download) |

See [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) for full attribution and license notices.

## Install

Download the latest signed macOS disk image from [GitHub Releases](https://github.com/ifeakinloye/locus/releases/latest) and drag `Locus.app` into `/Applications`. Locus checks GitHub Releases for updates and verifies SHA-256 checksums and macOS code signatures before installing new versions in-app.

## Build from source

Requirements: macOS 14 or newer on Apple Silicon, Rust (stable, edition 2024), and Xcode Command Line Tools. See [CONTRIBUTING.md](CONTRIBUTING.md) for Windows and Linux build dependencies.

```sh
cargo run -p locus-app --release
```

Launch with the built-in sample workspace and onboarding walkthrough:

```sh
cargo run -p locus-app -- --demo
```

Skip onboarding in demo mode:

```sh
cargo run -p locus-app -- --demo --no-onboarding
```

Test first-launch onboarding against an isolated temporary database using your compiled release bundle:

```sh
scripts/open-fresh-macos.sh
```

## Package a macOS release

`scripts/package-dmg.sh` builds the release binary, compiles and bundles the Vision OCR, Speech, and `llama-server` helpers into `Locus.app/Contents/Helpers/`, generates `Locus.icns` (and compiles `assets/icon/Locus.icon` into `Assets.car` on Xcode 26+), signs the bundle, and writes both `.dmg` and `.zip` artifacts with `.sha256` checksums.

Local ad-hoc package:

```sh
scripts/package-dmg.sh
```

Signed and notarized package for public distribution:

```sh
DEVELOPER_ID="Developer ID Application: Your Name (TEAMID)" \
NOTARY_PROFILE="locus-notary" \
scripts/package-dmg.sh
```

## Run tests

```sh
cargo test --workspace
```

## Documentation

- [METHODS.md](METHODS.md) — Researcher methods guide, sample systematic-review paragraph, data-flow table, limitations, and backup recovery.
- [SECURITY.md](SECURITY.md) — Vulnerability reporting, supported versions, and security scope.
- [CONTRIBUTING.md](CONTRIBUTING.md) — Prerequisites, tests, headless UI verification, and data-safety rules.
- [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) — Adapted source notices, dependency licenses, and model catalog terms.

## Disclaimer

Locus is an independent open-source project and is **not affiliated with, endorsed by, or sponsored by** Anthropic, OpenAI, Google, OpenRouter, Covidence, Rayyan, or Zed Industries / GPUI. All product names, logos, and trademarks are the property of their respective owners.

## License

MIT. See [LICENSE](LICENSE).
