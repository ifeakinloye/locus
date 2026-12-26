# Third-Party Licenses and Attributions

Locus itself is distributed under the [MIT License](LICENSE). This file documents adapted source code, bundled and linked dependencies, and downloadable model catalog licenses.

## Adapted Source Code

### `gpui-pdf` (MIT License)

The glyph extraction architecture in [`crates/locus-pdf/src/text.rs`](crates/locus-pdf/src/text.rs) is adapted from [`gpui-pdf`](https://github.com/packetThrower/gpui-pdf).

```text
MIT License

Copyright (c) 2026 Will Lehnertz

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### `T3 Code` (MIT License)

Provider authentication status checks, CLI login delegation, and auth architecture patterns in [`crates/locus-ai/src/auth.rs`](crates/locus-ai/src/auth.rs) and [`crates/locus-ai/src/lib.rs`](crates/locus-ai/src/lib.rs) are adapted from [`T3 Code`](https://github.com/pingdotgg/t3code).

```text
MIT License

Copyright (c) 2026 T3 Tools Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Core Bundled and Linked Dependencies

| Component | License | Role in Locus |
| --- | --- | --- |
| [`llama.cpp`](https://github.com/ggml-org/llama.cpp) (pinned `v1.2.0`) | MIT (`Copyright (c) 2023-2026 The ggml authors`) | Bundled `llama-server` local inference helper on Apple Silicon macOS (built via [`scripts/build-llama-server.sh`](scripts/build-llama-server.sh)). Includes vendored components under their respective licenses, including `nlohmann/json` (MIT), `cpp-httplib` (MIT), and `shaderc` (Apache-2.0, when used by the build). |
| [`gpui`](https://github.com/zed-industries/zed) | Apache-2.0 | Native GPU-accelerated UI framework (`gpui` / `gpui_platform`). |
| `gpui-component` / `gpui-kit-assets` | Apache-2.0 | UI components and bundled asset integration for GPUI. |
| [Lucide](https://lucide.dev) icons | ISC | UI icons. |
| [`hayro`](https://github.com/LaurenzV/hayro) | Apache-2.0 OR MIT | PDF parsing, interpretation, and rendering. |
| [`rusqlite`](https://github.com/rusqlite/rusqlite) | MIT | Rust bindings for SQLite. |
| [SQLite](https://www.sqlite.org/) | Public Domain | Embedded relational database (statically bundled via `rusqlite` `bundled` feature). |

Full `llama.cpp` license text is copied alongside the built binary as `build/llama/LICENSE-llama.cpp.txt`. Other Cargo dependencies and their licenses are recorded in `Cargo.toml` and `Cargo.lock`.

## Local Model Catalog Licenses

Locus does not bundle model weights in the application installer. Models listed in [`crates/locus-ai/src/builtin/catalog.rs`](crates/locus-ai/src/builtin/catalog.rs) are downloaded directly by the user from pinned Hugging Face revisions with SHA-256 verification and remain governed by their upstream licenses and terms:

| Model family | Catalog IDs | Upstream license / terms |
| --- | --- | --- |
| Qwen 3.5 / Qwen 4 | `qwen3.5-4b`, `qwen3.5-9b`, `qwen4-35b-a3b` | Apache-2.0 |
| Gemma 4 | `gemma-4-12b`, `gemma-4-26b-a4b` | Apache-2.0 |
| MedGemma 2 | `medgemma-2-e4b`, `medgemma-2-26b-a4b` | Google Health AI Developer Foundations Terms of Use |

> MedGemma is provided under and subject to the Health AI Developer Foundations Terms of Use found at https://developers.google.com/health-ai-developer-foundations/terms.

Users must review and accept the Health AI Developer Foundations Terms of Use in-app before downloading MedGemma 2 models.
