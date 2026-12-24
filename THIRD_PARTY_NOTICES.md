# Third-Party Notices & Attributions

Kepler is licensed under the **Apache License 2.0** (`LICENSE`). The following open-source projects were audited and used as technical upstreams, architectural references, or skill catalogs in accordance with their respective licenses:

1. **Herd (`herdrdev/herdr` v0.9.5)** — *Apache-2.0*
   - Repository: `https://github.com/herdrdev/herdr`
   - Usage: Architectural reference and manifest metadata for `kepler-terminal-engine`, `kepler-agent-discovery`, and `kepler-agent-adapters`.

2. **Graphify (`Graphify-Labs/graphify`)** — *Apache-2.0*
   - Repository: `https://github.com/Graphify-Labs/graphify`
   - Usage: Algorithmic reference for `kepler-knowledge-engine` (AST extraction, `extracted` vs `inferred` edge confidence, impact analysis, implemented natively in Rust with `tree-sitter` and `petgraph`).

3. **Agent Skills (`addyosmani/agent-skills`)** — *MIT*
   - Repository: `https://github.com/addyosmani/agent-skills`
   - Usage: `SKILL.md` workflow conventions and engineering skill catalog seeds in `kepler-skills-engine`.

4. **Autoresearch (`karpathy/autoresearch`)** — *MIT*
   - Repository: `https://github.com/karpathy/autoresearch`
   - Usage: Baseline/candidate experiment loop, reproducible metric comparison, and keep/discard semantics in `kepler-research-engine`.

5. **Gemini DemoLab (`google-gemini/demolab`)** — *Apache-2.0*
   - Repository: `https://github.com/google-gemini/demolab`
   - Usage: Deep Research evidence ledger and Creative Engine (`gemini-frontend-design`, `nano-banana-parallax`) skill definitions.

6. **Glaude cloud platform (internal upstream)** — *Apache-2.0*
   - Usage: Patterns ported into `crates/control-plane/src/cloud.rs`: read-only OVH host status and configuration, Compute Engine machine creation and the ComfyUI startup script (`crates/control-plane/src/cloud/`), GCP service account JWT bearer token flow, Compute Engine aggregated instance listing and redacted provider credential handling, reimplemented natively with `ring`, `reqwest` and `sqlx`.

7. **Speech models and libraries of `kepler-voice`**, loaded at run time from the user's folder and not distributed with Kepler:
   - Whisper models and `whisper.cpp` (*MIT*), Silero VAD (*MIT*), Kokoro 1.0 (*Apache-2.0*), ONNX Runtime (*MIT*).
   - `espeak-ng` (*GPL-3.0-or-later*): opened as a shared library that the user installs. A package that shipped it would have to follow its license.
