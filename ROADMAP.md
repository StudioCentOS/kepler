# Kepler Roadmap (M0–M3 & K12–K20)

One roadmap, one repository, one product. `main` holds all three layers:

- the Rust control plane and engines in `crates/` and `apps/cli`;
- the web client in `web/`;
- the Electron desktop app in `desktop/` (imported from the former `kepler_ui_good` tree).

`herdr` remains the terminal/CLI upstream reference.

## Status Legend

- `VERIFIED`: implemented, integrated, and proven by real automated tests executed on this machine.
- `DONE`: implemented and unit tested.
- `PARTIAL`: implemented and typechecked/tested in isolation, with an open integration or packaging gate.
- `NOT_STARTED`: not yet implemented or executed.

## Consolidation Baseline (M0–M3)

| Phase | Scope | Status | Evidence |
|---|---|---|---|
| **M0** | Forensic audit & ADR 0005/0006 | `VERIFIED` | `M0-forensic-audit.md`, `0005`, `0006` |
| **M1** | `kepler-terminal-engine` (PTY + pipe, ring buffer, resize, kill) | `VERIFIED` | 3 unit tests + `verify-m3.sh` |
| **M2** | `kepler-agent-discovery` (`PATH` scan, `--version` probe, 3-state capability matrix) | `VERIFIED` | 2 unit tests + 6 real CLIs discovered |
| **M3** | `kepler-agent-adapters`, `kepler-agent-runtime`, `agent_sessions`, `agent_session_events`, SSE `Last-Event-ID`, restart recovery, kill switch | `VERIFIED` | 5 runtime tests + 34 control-plane tests + `verify-m3.sh` + Chromium QA on `web/` |

## Consolidation & K12–K20 Roadmap

| Phase | Goal | Priority | Status | Evidence / Open Gate |
|---|---|---|---|---|
| **Phase B** | Electron Rust sidecar (`kepler-api`), `/api/v1/desktop/session`, dual-backend routing in `desktop/` | P0 | `VERIFIED` | `electron-vite build`, `electron-builder --linux --dir` (`resources/bin/kepler-api`), live Electron launch on `DISPLAY=:0` via `window.yoji.requestCommandCenter` -> Rust sidecar (`KEPLER_PORT=0`) -> PostgreSQL 16 |
| **K12** | `crates/knowledge-engine`: Rust/TS/JS/Python/SQL Tree-sitter AST, `petgraph`, `EXTRACTED` vs `INFERRED`, impact analysis, PostgreSQL (`0009`) | P0 | `VERIFIED` | 2 unit tests + E2E PostgreSQL index/explain/impact |
| **K13** | `crates/skills-engine`: `SKILL.md` parser, SHA-256 provenance, review gates, script sandbox, multi-CLI adapters, `~/.agents/` scan, PostgreSQL (`0010`) | P0 | `VERIFIED` | 2 unit tests + E2E import of 53 `~/.agents/skills` |
| **K14** | CLI Adapters & Herdr transport: capability matrix, process supervision, session recovery, `kepler-cli` | P0 | `VERIFIED` | 3 adapter tests + 6 real CLIs probed + `verify-m3.sh` |
| **K15** | `crates/research-engine`: experiment manifests, baseline/candidate evaluation, keep/discard, hardware budgets, PostgreSQL (`0011`) | P1 | `VERIFIED` | 2 unit tests + E2E PostgreSQL benchmark |
| **K16** | Deep Research workflow: evidence ledger, sources, claims, verification status (`verified`/`unverified`/`conflicting`), PostgreSQL (`0011`) | P1 | `VERIFIED` | Unit test `verifies_deep_research_claims_against_real_sources` + E2E `POST`/`GET /api/v1/research/reports` |
| **K17** | `crates/creative-engine`: design briefs, visual QA gate, provider-agnostic parallax adapter (`NullParallaxProvider`), PostgreSQL (`0011`) | P1 | `VERIFIED` | Unit test + E2E `brief -> 422 before QA -> QA pass -> approved` |
| **K18** | Autonomous Experiment Lab & Automations (`0012`, `0013`, `0023`): isolated Git worktree rollback, approval gate, and an honest `daily-self-evolve` scheduler (real five-field cron, one run per matching minute, `noop`/`triggered`/`failed` from what the order actually found). The daily order is **disabled by default** and only writes a read-only summary of drafts and failed reviews; it does not evolve code | P1 | `PARTIAL` | Unit test `runs_experiment_in_isolated_git_worktree_and_rolls_back`, cron tests, PostgreSQL claim/order test, E2E `keep -> 204`, `discard -> 422`, `daily-self-evolve -> noop or triggered` |
| **K19** | Research & Lab Dashboard in `desktop/`: `RustAgentRuntimePanel` + `RustEngineeringLabPanel` | P1 | `VERIFIED` | `npm run typecheck`, `npm run build`, `electron-vite build`, live Electron IPC test (`/agents/discover`, `/agents/sessions`, `/automations`) against PostgreSQL 16 |
| **K20** | Cross-Repository Knowledge Graph: `/api/v1/knowledge/cross-repo-impact` with tenant isolation | P2 | `VERIFIED` | E2E PostgreSQL cross-repo impact test |
| **GitHub CI & Release** | Push, remote GitHub Actions CI, Electron packaging (`electron-builder`) | P0 | `VERIFIED` | [PR #1](https://github.com/StudioCentOS/kepler/pull/1), [PR #3](https://github.com/StudioCentOS/kepler/pull/3), [PR #4](https://github.com/StudioCentOS/kepler/pull/4) merged. CI runs on GitHub-hosted runners, five jobs: Repository hygiene, Rust (fmt, clippy, tests, contract), Web client, Desktop app (frozen install, typecheck, 3,413 vitest tests in 353 files at 2026-12-15, web build, Electron build) and PostgreSQL end to end (`verify-m3.sh` + `verify-k12-k20.sh` + smoke). `main` protected: those checks required, no force-push; the merge rule is `0014`, and migrations follow `0019`. The AppImage from `scripts/build-vdo-arch.sh` opens the Command Center on a real display. |
| **Consolidation** | One `main`: Rust control plane, `web/`, and the Electron desktop app under `desktop/` | P0 | `VERIFIED` | The former `kepler_ui_good` tree is imported into `desktop/` with its own pnpm workspace. Repairs needed to make it stand: `deploySetup.ts` restored (57 lines, it had been cut to 7), `useAppVisible`/`subscribeAppVisible`/`defaultShortcut(pcKeys)` restored, the private i18n declaration in the web tsconfig, `@google/genai` shipped in the runtime list, and `guardFileDrops()` actually called at boot. Each run now gets its own worktree root, so two runs on one machine no longer collide. |

## Notes on CI

CI runs on GitHub-hosted runners, one clean VM per job, only for pushes and for pull requests opened from a branch inside this repository (a fork never gets a run). The PostgreSQL job brings its own `postgres:16-alpine` on a kernel-picked loopback port.
