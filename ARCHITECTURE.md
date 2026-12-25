# Architecture

Kepler is a Rust control plane, a PostgreSQL database and a React client. This document describes
the boundaries, the data flow and the rules that keep the product one system.

## The system at a glance

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture/kepler-overview-dark.svg">
  <img src="docs/architecture/kepler-overview-light.svg" alt="Kepler: the desktop chat reaches the loopback BFF through the Electron main process, the BFF reaches the model providers and the local state, and the control plane with PostgreSQL serves the same contract to the web client">
</picture>

Every arrow is checked against the source at the commit pinned in
`docs/architecture/kepler-overview.archify.json`: the renderer never fetches
`app://`, the loopback BFF is reachable only with the per-launch credential, and the Rust routes are
reached from the desktop only when `KEPLER_CONTROL_PLANE_URL` is set (501 otherwise).

## Components

```text
┌──────────────────────────────────────────────┐
│ Command Center (React)                       │
│ desktop/src/renderer/src/command-center      │
└───────────────┬──────────────────────────────┘
                │ window.kepler bridge (Electron) or /api/v1 (browser)
┌───────────────▼──────────────────────────────┐
│ Electron main / preload                      │
│ desktop/src/main, desktop/src/preload        │
└───────────────┬──────────────────────────────┘
                │ /api/v1
┌───────────────▼──────────────────────────────┐
│ crates/control-plane: Axum router, auth,     │
│ stores, orchestration                        │
└───────────────┬──────────────────────────────┘
                │ SQLx
┌───────────────▼──────────────────────────────┐
│ PostgreSQL 16                                │
└──────────────────────────────────────────────┘
```

The control plane is the single backend and PostgreSQL is the database
([decision 0022](docs/decisions/0022-rust-only.md)). In production, the control plane serves the
built Command Center and `/api/v1`; the browser edition uses the same build at `/app/`.

## Control plane modules

| Module | Responsibility |
|---|---|
| `api` | Router assembly, CORS, health, projects, auth handlers, guards |
| `auth` | Users, organizations, memberships, sessions, roles, password hashing |
| `domain` | Shared project types |
| `swarm` | Runs, tasks, dependencies, memories, evidence, events, project tree |
| `workflow` | Durable workflow executions, claims, approvals and recovery |
| `brain` | Decisions, lessons, organization brain entries and version history |
| `agents` | Agent registry, runtime definitions, invocation preview |
| `orchestrator` | Planning endpoint that turns a run into tasks |
| `automations` | Scheduled orders: cron definitions, runs and local agent scan |
| `boards` | Whiteboard pages with version-checked saves |
| `creative` | Design briefs and visual QA reports |
| `knowledge` | Code-graph indexing, query, explain and impact |
| `research` | Experiments and research reports |
| `skills` | Skills registry: import, review and selection |
| `teams` | Project team roster and its versions |
| `billing` | Stripe subscription plans, invoices and signed webhook ingestion |
| `state` | Pool, stores and migration bootstrap |
| `error` | One JSON error shape for the whole API |
| `openapi` | The generated OpenAPI document |

Binaries:

- `kepler-api` serves the API and runs stale-workflow recovery every 30 seconds.
- `export-openapi` prints the contract; `make contract` writes `contracts/openapi.json`.
- `kepler-mcp` (crate `crates/mcp-server`) is an MCP server, over stdio or over loopback HTTP, with one tool per contract
  operation, signed with the caller's session; see [its README](crates/mcp-server/README.md).
- `kepler history` (crate `crates/agent-history`) reads the transcripts of the coding agents into a folder of their
  owner ([decision 0051](docs/decisions/0051-a-history-of-the-agents.md)). `crates/secret-filter` cleans every text first.

## Request flow

1. The client calls `/api/v1/...` with `Authorization: Bearer <session token>`.
2. `require_auth` resolves the token to a user, organization and role.
3. Project and run guards verify that the resource belongs to the caller's organization.
4. The store executes SQLx queries scoped by organization or project.
5. Errors return `{ "code": "...", "message": "..." }` with a stable status code.

Tenancy is enforced at the store boundary and again in guards for nested resources. A missing
resource and a resource from another organization are both reported as unavailable, so the API does
not leak existence.

## API rules

- All product endpoints live under `/api/v1`. `/health` stays unversioned.
- The OpenAPI document is generated from `#[utoipa::path]` annotations. It is checked in and CI
  fails when it drifts.
- Authentication is a bearer session token stored hashed at rest.
- Request bodies are typed Rust structs. Unknown fields are rejected by serde defaults where the
  type is strict.
- List endpoints return either an array or an object with `items`, as declared in the contract.
- Errors keep the same shape and never include internal SQL.

## Data model

Core tenancy: `organizations`, `users`, `memberships`, `sessions`.

Work: `projects` → `runs` → `tasks` → `evidence_records`. `tasks.depends_on` stores the task graph.
`events` is the append-only run stream. `memories` stores project knowledge by agent and kind.

Knowledge: `decisions`, `lessons`, `organization_brain_entries` and
`organization_brain_entry_versions`. Entries can be project-scoped or organization-wide, and a new
entry can supersede an older one while the versions stay queryable.

Agents: `agent_registrations` stores runtime, model, prompt, tools and status per organization,
optionally scoped to a project.

Migrations are embedded at compile time with `sqlx::migrate!` and run on startup. The schema is
forward-only; a released migration is never edited.

## Authentication and tenancy

- Passwords are hashed with Argon2id.
- Sessions are random 32-byte tokens, stored as SHA-256 hashes. The plaintext token exists only in
  the response and in the client.
- Roles: `owner`, `admin`, `member`, `viewer`. Management and creation rules are enforced in
  handlers. One middleware refuses every change made with a `viewer` session, so a new mutating
  route is closed to viewers unless it is listed as read-only.
- An identifier sent in a request body (project, task, run, idempotency key) is checked against
  the resource the caller was authorized for.
- The Command Center keeps the session token in memory; closing the window ends the session. Bearer
  tokens stay the API contract.

## Deployment

`docker compose up --build` starts:

- `db`: PostgreSQL 16 with a named volume and a health check.
- `api`: the release binary, migrations applied on startup, health check on `/health`.

The control plane is the one origin ([decision 0022](docs/decisions/0022-rust-only.md),
completed by R8.3): with `KEPLER_WEB_DIR` set it serves the built Command Center, and every
`/api/v1` route has a Rust handler. Unregistered API paths answer 404.

The database port is published on `127.0.0.1` only and defaults to `5433` to avoid collisions.

## Decisions

Architecture decisions are recorded in `docs/decisions/`. The comparison that selected these
components from the two predecessor repositories is in
`docs/ablations/0001-two-repositories.md`.
