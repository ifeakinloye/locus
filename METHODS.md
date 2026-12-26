# Locus Researcher Methods & Reproducibility Guide

This guide explains how Locus uses AI during full-text PDF screening, what data leaves your device, known limitations, and how to document and recover your screening records.

> **Not for clinical use.** Locus is a research screening aid. It is not a medical device and must not be used for diagnosis, prognosis, or treatment decisions.

## What Locus's AI does — and does not — do

**What it does:**
- Evaluates extracted full-text PDF content (and optional rendered page images for tables or figures) against your user-defined inclusion, exclusion, and multi-option criteria.
- Requests verbatim supporting quotes for each criterion verdict and verifies those quotes against the extracted PDF text using strict normalized matching (`crates/locus-pdf/src/text.rs`) before highlighting them on the page.
- Optionally runs a second AI model (`AI 1` and `AI 2`) to highlight criterion-level disagreements for review, and supports per-project `"Hide AI until I decide"` blinding (shipped in `v1.0.0`) so you can record a decision before revealing AI suggestions.
- Computes PRISMA 2020 screening totals and primary exclusion-reason counts from your recorded decisions.

**What it does not do:**
- It **never substitutes for a second independent human reviewer**. Even when both `AI 1` and `AI 2` are enabled, the workflow is **single-human + AI-assisted screening**, not two-human dual screening.
- It **never records final decisions on your behalf**. The human reviewer checks the highlighted passages and records every final Include, Exclude, or Unsure decision.
- It does not guarantee that a verdict is logically right just because its quote is real. The built-in interactive tutorial includes a deliberate example of a real quote paired with an incorrect AI verdict.

## Sample Methods Paragraph

Adapt the bracketed fields to match your review protocol and actual tool settings:

> Full-text screening was performed by a single human reviewer assisted by Locus (version [X.Y.Z]; https://github.com/ifeakinloye/locus), a desktop PDF screening application. Eligibility criteria from the review protocol were entered as structured inclusion, exclusion, and multi-option items and evaluated by [model name(s) and version(s), e.g., Qwen3.5 9B locally via llama-server / Claude Sonnet via OpenRouter / AI 1: model A and AI 2: model B]. For each criterion, the model returned a structured verdict supported by verbatim quotes verified against the extracted PDF text; scanned PDFs were processed locally using [macOS Vision OCR / external OCR tool] prior to screening. The human reviewer inspected all flagged passages and AI rationales and made every final Include, Exclude, or Unsure decision; AI outputs were not treated as a second independent human reviewer. Screening decisions, primary exclusion reasons, criterion verdicts, and the exact protocol criteria were exported as `decisions.csv`, `evidence.csv`, `protocol.md`, and `criteria.json` to preserve an audit trail. PRISMA 2020 full-text counts and primary exclusion-reason totals were generated directly from the final human decisions.

For reproducibility, archive alongside your review supplement:
- `decisions.csv` (paper titles, file paths, final human decisions, primary exclusion reasons, AI suggestions, reviewer notes, and per-criterion verdicts)
- `protocol.md` (screening protocol text)
- `criteria.json` (structured criterion definitions and ordering)
- `evidence.csv` (per-citation quote and verification log; shipped in `v1.0.0`)
- The exact model ID(s), provider, date of screening, and (for local catalog models) GGUF filename/SHA-256 from `crates/locus-ai/src/builtin/catalog.rs`.

## Data-Flow and Privacy Table

| Mode / Provider | PDF text & page images leave device? | What is sent over the network | Where credentials are stored |
| --- | --- | --- | --- |
| **Offline local models** (built-in `llama-server` on Apple Silicon, Ollama, LM Studio, local loopback) | **No** | Nothing during screening or chat (one-time model download from Hugging Face for built-in catalog models, verified by SHA-256). | None required. |
| **Direct API keys** (Anthropic, OpenAI, Gemini; shipped in `v1.0.0`) | **Yes** (to the selected provider API) | Protocol criteria, extracted PDF text/chunks, optional rendered page images, and chat messages sent directly to the chosen API vendor. | OS keyring (`keyring` crate). |
| **OpenRouter** (OAuth PKCE or API key) | **Yes** (to OpenRouter and the routed upstream model) | Protocol criteria, extracted PDF text/chunks, optional rendered page images, and chat messages sent to `openrouter.ai`. | OS keyring (`locus.openrouter`). |
| **CLI providers** (Claude Code, Codex, Antigravity) | **Yes** (via the installed official CLI to its vendor) | Protocol criteria, extracted PDF text/chunks, and chat messages passed to `claude`, `codex`, or `agy`; CLIs run in isolated temp directories with non-Locus tools blocked. | Managed solely by each official CLI (Locus never reads or stores CLI credentials). |
| **PDF metadata formatting — Offline only (default)** | **No** | Nothing. Metadata is extracted locally from the PDF. | None required. |
| **PDF metadata formatting — Online (opt-in)** | **No** (PDF contents never sent) | Extracted identifiers (DOI, PMID, PMCID, publisher IDs), or—when no identifier is found—**paper title and publication year**, sent to Crossref (`api.crossref.org`), PubMed/PMC (`pmc.ncbi.nlm.nih.gov` / NCBI E-utilities), and OpenAlex (`api.openalex.org`). | None required. |

> **Check institutional ethics / publisher rules before using cloud providers.** Unpublished manuscripts, licensed PDFs, or sensitive research datasets may require offline local models only.

## Known Limitations

- **Single human reviewer:** Two-AI comparison (`AI 1` / `AI 2`) does not fulfill review standards that mandate two independent human screeners (e.g., Cochrane / PRISMA best practice for dual human screening).
- **Plausible errors with real quotes:** Quote verification confirms that a quoted passage appears in the PDF text, not that the AI interpreted the passage correctly (e.g., wrong population subgroup, protocol-only paper without results, or inverted negation).
- **OCR accuracy on scanned PDFs:** Scanned documents rely on local Apple Vision OCR on macOS; ligatures, multi-column layouts, or rotated tables can introduce text errors that affect both keyword flags and quote matching. Inspect the rendered PDF page directly when uncertain.
- **Model variability:** Cloud API models can change silently over time and produce non-deterministic outputs across runs. Record provider, model ID, and screening dates.
- **Platform limits:** Built-in `llama-server` runs only on Apple Silicon macOS (`arm64`, macOS 14+). Windows `x86_64` uses Ollama, LM Studio, APIs, or CLIs. macOS Intel is not supported.

## Rolling SQLite Backups and Recovery

Locus stores your projects, criteria, assessments, notes, and OCR text in a single SQLite database (`locus.db`, mode `0600` on Unix):

| Platform | Default `locus.db` path | Rolling backups directory |
| --- | --- | --- |
| **macOS** | `~/Library/Application Support/Locus/locus.db` | `~/Library/Application Support/Locus/backups/` |
| **Windows** | `%APPDATA%\Locus\locus.db` | `%APPDATA%\Locus\backups\` |
| **Linux** | `$XDG_DATA_HOME/locus/locus.db` (or `~/.local/share/locus/locus.db`) | `backups/` next to `locus.db` |

Locus creates an idempotent daily snapshot via SQLite `VACUUM INTO` named `locus-YYYY-MM-DD.db` (mode `0600` on Unix) and retains the **30 most recent** daily backups (`DEFAULT_MAX_BACKUPS = 30`), pruning older snapshots automatically. Locus also creates an automatic pre-migration snapshot (`locus-pre-migration-v<old>-<timestamp>.db`) before upgrading the database schema.

### How to restore a backup

1. **Quit Locus completely.**
2. Open the directory containing `locus.db` and copy your current `locus.db` (plus any `locus.db-wal` / `locus.db-shm` files) somewhere safe as a fallback.
3. Delete any stale `locus.db-wal` and `locus.db-shm` files next to `locus.db`.
4. Copy the chosen `backups/locus-YYYY-MM-DD.db` file into place as `locus.db`.
5. Relaunch Locus and verify your projects and decisions.
