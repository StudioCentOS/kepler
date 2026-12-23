# Rust only: state and backlog

The decision is [0022](../decisions/0022-rust-only.md). This file says where the work is.

## State on 2026-12-20

- The Node server is gone. `desktop/server.ts` and `desktop/src/server` do not exist: every
  `/api/v1` route has a handler in `crates/control-plane`, and the control plane serves the built
  interface. The OpenAPI contract lists 350 paths and 427 operations.
- What still runs in TypeScript: the Command Center (`desktop/src/renderer`, one client for the web
  and the desktop app) and the Electron shell. No server is left in it: the five calls that need the
  user's machine (updates, GitHub and three Docker calls, `desktop/src/main/workspaceTools.ts`) are
  answered inside the main process.
- Rust: 13 crates and `apps/cli`.

## Backlog

| ID | Work | Done when | Status |
|---|---|---|---|
| R9 | The three Docker calls, GitHub and the update check of the desktop app | no express in the desktop app: done, they are plain functions of the main process. They read the user's machine, so no control plane answers them; they become Rust with the shell | done; the rest goes with E1 |
| U1 | Spike: one real screen in Dioxus, web and desktop, measured | numbers for memory, load time, size | needs owner (new dependency) |
| U2 | Move screens one by one | no React | blocked by U1 |
| E1 | Replace the Electron shell | the desktop app is a Rust binary | blocked by U1 |

## Open product requests

Chat and voice: the Orchestrator runs every action from the chat and from a voice client (`kepler voice`),
with a confirmation for what is hard to undo. Also tracked: computer control with levels, a sandbox for
agent scripts, signed pairing for remote access, an explanation for each answer, a brain health check,
and undo for a whole task.
