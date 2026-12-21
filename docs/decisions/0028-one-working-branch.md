# 0028: One working branch, a copy of it for each agent

- **Status:** Accepted
- **Date:** 2026-12-21
- **Amends:** `0027-main-and-dev.md` (how work reaches `dev`)

## Context

Every agent session made a git worktree and a branch in the project's checkout: `kepler/mission-*` for a
terminal session, `kepler/chat-*` for a direct conversation, `autcir/*` for a step of a Brain plan. On
2026-12-21 the maintainer's checkout held 234 worktrees and 226 branches. Most of them were merged and
forgotten; 43 held work that was never merged. A branch per session hides work instead of sharing it.

## Decision

1. A repository has `main` and `dev` only. `dev` is the one working branch; `main` holds releases.
2. An agent works in its own clone of the project, one folder per agent, made once and reused
   (`crates/control-plane/src/agent_copy.rs`). The clone is on `dev`, or on the default branch of a
   project that has no `dev`, and pushes where the project pushes.
3. The agent commits only the files it changed, runs `git pull --rebase` and pushes to `dev` at once.
   It never makes a branch. A copy with uncommitted work is left as it is.
4. Kepler adds no branch and no worktree to the project's checkout for a session, a direct conversation
   or a Brain plan step. Closing a session leaves its copy in place for the agent's next session.
5. `dev` is protected against deletion and force push; it no longer requires a pull request. `main`
   keeps every rule of decision 0027: a release is one pull request from `dev`, with the CI checks green.

## Consequences

- Work in progress is visible on `dev` within minutes, not on a branch nobody opens.
- Two agents that touch the same file meet at `git pull --rebase`, not at a merge days later.
- The swarm still runs each order in a worktree of its run, removed when the run ends: moving the
  workers to copies is the next step of the same change.
