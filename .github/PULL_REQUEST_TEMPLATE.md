## Summary

Describe the change and why it is needed.

Related issue: <!-- e.g., Fixes #123 -->

## Environment Tested

- **OS / arch:** <!-- macOS Apple Silicon / Windows x86_64 / Linux -->
- **AI provider (if applicable):** <!-- None / Local / OpenRouter / Direct API / CLI -->

## Verification

- [ ] `cargo test --workspace` (or `cargo test -p locus-pdf -p locus-core -p locus-ai` if platform-limited)
- [ ] Headless UI check via `.agents/skills/verify-locus/` (for visible or interactive changes on macOS), with PNGs inspected
- [ ] Platform-specific limitations or untested paths noted below

## Safety and Licensing

- [ ] No real study PDFs, patient data, `locus.db` files, or API keys are committed or attached
- [ ] `THIRD_PARTY_LICENSES.md` updated if external code, bundled helpers, or notable dependencies were added or changed
- [ ] Documentation (`README.md`, `METHODS.md`, `SECURITY.md`, etc.) updated if user-facing behavior or privacy/data flows changed

## Notes

<!-- Describe any follow-up work or limitations. -->
