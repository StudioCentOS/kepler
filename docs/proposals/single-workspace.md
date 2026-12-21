# Kepler as the single workspace for all sessions

Status: proposal, not code. Order of delivery: A, B, C, D. No new service: the Rust control plane, PostgreSQL and existing Herdr API do the work. Each letter is one PR with its own migration and tests.

## Starting facts

Kepler already has projects (12), per-project versioned teams with `coordinator`, `worker`, `reviewer`, `monitor` roles (0017), task attempts with leases (0018), memory with status/reviewer, scoped Brain, notifications, questions, governor, budgets and `herdr_sessions` (0051). What is missing is adoption and the links between these pieces: `tasks` is empty, there are 4 runs (2 failed), Herdr sessions are not Kepler agents, there is no handoff with receipt, and the policy engine is not wired to teams.

The two decisions saved in Kepler memory (reviewer score threshold 9 and the X rules) are the source of truth: the implementation reads them, it does not duplicate them as new constants.

## A. Every Herdr session is a Kepler agent

Goal: a session started in Herdr appears in Kepler as an agent with a name, project, state and last heartbeat, without a second registry.

- Reuse `herdr_sessions` as the live session-agent record. Keep `agent_registrations` as the roster of reusable agents (coordinator, verticals, project copies) and add a nullable link from a session to its team member / registration.
- A thin session hook calls `POST /api/v1/herdr/sessions` on start and `POST /api/v1/herdr/sessions/{pane_id}/heartbeat` every 30 s (or on Herdr state change); `POST .../end` closes it. The same data is reconciled from the existing `agent.list` / `session.snapshot` socket API from `docs/herdr` when a heartbeat is missed, using `herdr agent wait` / events rather than polling every second.
- Fields: alias/name (Herdr `agent` name), `project_id` (from workspace metadata or explicit `--project`), `pane_id`, `cli_id`, `model`, `state` (`working`, `idle`, `blocked`, `done`, offline after 2 missed heartbeats), `last_heartbeat_at`, `last_activity_at`.
- Expose this in the existing agent/session API and Live view (`GET /api/v1/agents/sessions`, existing SSE). No new table if the existing columns suffice; otherwise add only `last_heartbeat_at` and a nullable `agent_registration_id`.
- Acceptance: start a named Herdr agent in a project workspace; within 30 s it appears with name, project, working state and heartbeat; block it -> `blocked`; stop it -> `offline`/ended while its last heartbeat stays in history. A session with no project is shown as unassigned, never guessed.

## B. Project board: orders are tasks, handoffs are messages with read receipts

Goal: replace `hc send` between sessions with one board per project.

- Orders are the board's tasks: reuse `project_task_cards` (already per project with keys, state and order) and link a card to an executable `tasks` row / `run` when it is dispatched. Keep the existing order shape (goal, files, steps, verify) as the task content; no second task model.
- Add `project_messages` (or `handoffs`): `id`, `organization_id`, `project_id`, `task_id` (optional), `from_session_id`/`from_agent_id`, `to_session_id`/`to_agent_id`, `subject`, `body`, `created_at`, `read_at`. A message is addressed to one agent/session (or a team role); listing returns unread count; `POST /api/v1/projects/{project_id}/messages/{id}/read` or PATCH stamps `read_at` once and emits a realtime event so the sender sees the receipt.
- Clients: web board and Command Center show tasks and handoffs; a session reads its inbox with one API call and marks read. `hc send` becomes a thin wrapper over this endpoint during migration; after A+B no agent needs `hc send` to talk to another Kepler session. Nothing is written into a chat or a terminal transcript as the source of truth.
- Acceptance: session A posts a handoff to session B in project P; B sees unread=1, marks read, A and the board show the read receipt with timestamp; the message and task survive restart; cross-project recipients are refused.

## C. Preconfigured teams per brand, with the reviewer score rule

Goal: every brand project starts with a usable team; a human does not assemble it by hand.

- Reuse the versioned team (0017) and seed version 1 for each brand project with: one `coordinator` (Orchestrator), `worker` agents by role/vertical needed by that brand, one `reviewer` on a different model/provider from the writer, and one `monitor` responsible for the production view in D. Store the template as data in the project (or a shared seed), not as code branches per brand.
- Enforce at team save and dispatch: reviewer model family/provider != writer model family/provider; at least one worker; exactly one reviewer; the existing roster rules stay. Reviewer output carries a 1–10 score; only `>= 9` passes (decision from Kepler memory), below 9 returns `needs_changes` with the missing points and the task stays on the board. Every review stores the score, model and reviewer member in `task_reviews`.
- The X rules already saved in Kepler memory are applied by the policy/governor layer to posting/messaging and read by this team setup; no duplicated rule constants.
- Acceptance: a new brand project gets its team version 1 with all four roles; saving a team with the writer's model as reviewer is refused; a review scoring 8 fails and returns to the worker, 9 passes; a project with no configured model falls back to the existing route resolution, never invents a model.

## D. Production view per project

Goal: one read-only view answers: is it up, what shipped last, what is failing, who is working.

- Per project show: configured services and their last known state (`up`/`down`/`unknown`, source and checked-at timestamp; `unknown` when no fresh check exists), last release (version/commit/time from release records or tag), open incidents/errors (existing `incidents` + recent failed tasks/notifications with links), and active agents from A (`working`/`blocked`/`idle` with last heartbeat).
- Start with the data Kepler already has: `incidents`, `notifications`, `repositories`/sync status, `runs`/`tasks`/`task_reviews`, `herdr_sessions`, `audit_events`; add only a small `production_checks` / `deployments` record if a service check or release event has no existing home. No new monitoring daemon: a scheduled check (existing routines/automations) may write service state, and the view says `unknown` without fresh data.
- Access: organization/project scoped, read-only for viewers; one endpoint such as `GET /api/v1/projects/{project_id}/production` plus the web/Command Center panel. No automatic deploy or restart from this view.
- Acceptance: a project with an open incident, a recent failed run and a live Herdr agent shows all three with timestamps and links; a project with no checks shows `unknown`, not green; a viewer can read but not mutate; another organization gets 404.

## Delivery order and boundaries

1. A first: identity and heartbeat are the base for B and D.
2. B next: board tasks and handoff receipts; migrate `hc send` to the API.
3. C after B: team templates, reviewer model separation and score 9.
4. D last: production view consuming A, incidents, releases and checks.

Out of scope: rewriting Herdr, a new message broker/queue, LLM routing (OpenVidia stays), replacing notifications or the Brain store, and writing code that changes production state from the view. Each step lands as one PR behind existing auth and organization/project guards, with PostgreSQL tests (and a real browser check for the board/view).

