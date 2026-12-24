# 0040: A plan lives in the answer that wrote it

- **Status:** Accepted
- **Date:** 2026-12-24
- **Related:** `0009-swarm-board.md`, `0012-brain-is-the-home.md`, `0021-orchestrator-model-endpoint.md`

## Context

The Plans page read `brain_plans`, a table that nothing fills since the conversation moved to the
control plane. The plans a person sees in the chat are `plan` events of an answer. The page was empty or
showed old rows, and a plan started from the chat lost the tie to its run when the window closed.

## Decision

1. The Plans page reads the `plan` events, through `GET /orchestrator/plans`. There is no second table.
2. A launch names the answer it came from, and is written there as a `dispatch` event, the same one the
   Orchestrator writes when it starts a plan by itself.
3. Deleting marks the event (`deleted_at`). The conversation keeps the plan, and it can be put back.
4. The orders can change until the plan starts. After that they are what was run.
5. The old page is removed. The old routes under `/brain/plans` stay until their other readers are gone.
6. Deleted notes follow the same idea: they are archived, the list shows them for 30 days, and one that a
   newer note replaced is not offered.

## Consequences

- No migration: both marks live in columns that exist.
- What a plan says in the chat and in the list cannot differ.
- A plan older than the 200 newest is reached from its conversation.
