# kepler-mcp

A stdio MCP server that drives Kepler through its own API. Every operation in
`contracts/openapi.json` is one tool, named `kepler_<operationId>`, so the list follows the
handlers (`make contract-check` keeps the contract true). Each call runs with the session of the
account the server signed in as: the API's role checks and organization scoping apply unchanged.

The server opens no port. It reads JSON-RPC from stdin and writes to stdout; logs on stderr carry
the method, the path and the status, never a header, a body or a query string.

## Configuration

| Variable | Meaning |
|---|---|
| `KEPLER_API_URL` | The API origin, default `http://127.0.0.1:8080`. Plain `http` only to a loopback address; anything else must be `https`. |
| `KEPLER_API_TOKEN` | A session token. |
| `KEPLER_EMAIL`, `KEPLER_PASSWORD` | Signs in with POST /api/v1/auth/login and keeps the session in memory; a 401 signs in again once. |
| `KEPLER_DESKTOP_CREDENTIAL` | The desktop credential of a local instance, exchanged with POST /api/v1/desktop/session. |
| `KEPLER_MCP_TIMEOUT_SECS` | Timeout of one call, default 30 (1 to 300). Connecting has its own 5 s limit. |
| `KEPLER_MCP_TAGS` | Comma-separated contract tags to expose (for example `projects,agents`); unset exposes all. With tags set, `kepler_request` is not offered. |

The first credential found wins, in the order of the table. Put the value in the environment from a
secret store when the server starts; never write it in a config file.

## Tools

- One per contract operation: projects, teams and agents, runs, tasks and the swarm, agent sessions
  (state, input, interrupt, terminate, output), the Brain, plans, workflows, the browser inspector,
  policies, model routes, budgets, integrations and the rest.
- Stream routes (`kepler_stream_session_output`, `kepler_stream_events_runs`, ...) read for
  `max_seconds` (default 5, at most 60) and return what arrived; `last_event_id` resumes.
- `kepler_project_get` reads one project, `kepler_project_archive` sets its status to `archived`.
- `kepler_request` calls any other `/api/v1` path with the same session; authentication and desktop
  routes are read-only there.

Not exposed, because each one exchanges or returns a credential: `login`, `register`, `logout`,
`desktop_session`, `create_service_token`. The browser follows
[decision 0011](../../docs/decisions/0011-browser-is-a-permissioned-tool.md): the tools inspect a
page and report the Chrome MCP status, they never grant an agent a browser.

A response body is cut at 512 KiB, and string values under credential-shaped keys (`token`,
`password`, `secret`, `apiKey`, ...) are replaced with `[redacted]`.

## Mount it with mcpfs

```bash
cargo build --release -p kepler-mcp
mkdir -p ~/mcp/kepler
KEPLER_API_URL=http://127.0.0.1:8080 KEPLER_API_TOKEN="$(your-secret-store get KEPLER_API_TOKEN)" \
  mcpfs-fusefs mount stdio:// ~/mcp/kepler -- target/release/kepler-mcp
```

Run it under a user service (`systemd-run --user --unit=mcpfs-kepler ...`) to keep it mounted. The
mount shows `tools/<name>` (one file per tool, its schema readable) and `search`.

## Use it from another agent

```bash
ls ~/mcp/kepler/tools | grep project
mcpfs invoke ~/mcp/kepler/tools/kepler_list_projects '{}'
mcpfs invoke ~/mcp/kepler/tools/kepler_create_project '{"body": {"name": "trial"}}'
mcpfs invoke ~/mcp/kepler/tools/kepler_stream_session_output '{"session_id": "...", "max_seconds": 10}'
mcpfs search ~/mcp/kepler/search --tools session
```

An MCP client can also start the binary itself: give it `kepler-mcp` as a stdio command with the
variables above in its environment.
