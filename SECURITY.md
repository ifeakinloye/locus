# Security Policy

## Reporting a Vulnerability

Please report security vulnerabilities privately through GitHub Private Vulnerability Reporting:

**<https://github.com/ifeakinloye/locus/security/advisories/new>**

Do **not** open public GitHub issues for security vulnerabilities.

> **Privacy reminder:** Never include confidential or unpublished manuscripts, patient or participant data, `locus.db` files, or API keys in a vulnerability report. Use synthetic text, minimal reproductions, or redacted logs instead.

When reporting an issue, please include:

- Locus version and OS/architecture (e.g., macOS Apple Silicon, Windows `x86_64`, Linux)
- Affected component (updater, PDF parsing/citation verification, CLI adapter, MCP server, local `llama-server`, keyring/auth, etc.)
- Steps to reproduce or a minimal proof of concept
- Potential security impact

## Supported Versions

| Version | Supported |
| --- | --- |
| `1.0.x` | Yes |
| `< 1.0` | Best-effort (upgrade to the latest release) |

## Security Scope

The following areas are in scope for security reports:

- **Auto-updater integrity and signing.** Verification of GitHub Release `.sha256` sidecars, strict macOS `codesign` checks, bundle identifier (`io.github.ifeakinloye.locus`) and `TeamIdentifier` matching, and atomic bundle replacement in [`crates/locus-app/src/updater.rs`](crates/locus-app/src/updater.rs).
- **PDF prompt injection and quote verification.** Escapes allowing untrusted PDF content to bypass instruction boundaries, fabricate verified citations, or manipulate [`crates/locus-pdf/src/text.rs`](crates/locus-pdf/src/text.rs) quote matching.
- **CLI provider sandboxing.** Escapes from Locus's isolated temporary working directories, disabled tool configurations (`claude.rs`, `codex.rs`), or Antigravity's layered isolation (`HOME` isolation, MCP allowlist, `--settings` deny rules, `PreToolUse` hook, and unexpected-tool turn abort in [`crates/locus-ai/src/antigravity.rs`](crates/locus-ai/src/antigravity.rs)).
- **Loopback MCP server and local `llama-server` auth.** Exposure beyond `127.0.0.1`, missing or timing-unsafe bearer token verification on [`crates/locus-ai/src/mcp_server.rs`](crates/locus-ai/src/mcp_server.rs), or unauthenticated access to local tool endpoints.
- **Keyring credential handling.** Storage, transmission, or logging of OpenRouter or API keys managed via the OS keyring (`keyring` crate), or unintended reading/exporting of credentials owned by external CLIs (`claude`, `codex`, `agy`).
- **Local storage permissions.** Exposure of `locus.db`, WAL/SHM sidecars, or rolling backups in `backups/` (expected mode `0600` on Unix).

## Out of Scope

- Vulnerabilities inside upstream AI providers, hosted model APIs, or third-party CLI binaries themselves (report those directly to the respective vendor).
- Model hallucinations or inaccurate screening verdicts when quotes are genuinely present in the source PDF (see [METHODS.md](METHODS.md)).
- Physical access attacks against an unlocked user account.
