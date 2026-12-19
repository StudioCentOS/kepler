# Driving Kepler from a shell

`kepler` talks to a running control plane with the same API, the same session rules and the same
redaction as [`kepler-mcp`](../crates/mcp-server/README.md). An agent that can run a command can use
Kepler: no browser, no screen, no pointer to share. Every command prints JSON unless it says
otherwise, logs go to stderr, and a failed call exits with 1.

```bash
cargo build --release -p kepler-cli        # binary: target/release/kepler
```

## Sign in

The CLI reads the same variables as `kepler-mcp`:

| Variable | Meaning |
|---|---|
| `KEPLER_API_URL` | The API origin, default `http://127.0.0.1:8080`. Plain `http` only to a loopback address. |
| `KEPLER_API_TOKEN` | A session token. |
| `KEPLER_EMAIL`, `KEPLER_PASSWORD` | Signs in and keeps the session in memory. |

To get a session token without typing a password on a command line, read it from the terminal and
let the CLI write the token to a new file that only you can read:

```bash
read -rs P; printf %s "$P" | kepler login --email you@example.com --token-file ./kepler.token; unset P
```

Move the token into a secret store and delete the file. The session lasts a few days. A runner
service token does not work here: those are for runners only.

## Commands

| Command | What it does |
|---|---|
| `kepler whoami` | The account, organization and role of the session. |
| `kepler projects [--json]` | Name, id and status of every project. |
| `kepler team <project>` | The team of a project: members, roles, budgets. |
| `kepler brain <project>` | The Brain notes of a project and of its agents. |
| `kepler ask <project> <message...> [--model <id>] [--json]` | Sends a message to the Orchestrator and prints the answer. A plan is shown, never started. |
| `kepler tools [filter]` | One tool per operation of `contracts/openapi.json`. |
| `kepler call <tool> [<json>\|-]` | Runs a tool with JSON arguments. `-` reads them from stdin. |
| `kepler get\|post\|put\|patch\|delete <path> [<json>\|-]` | Any `/api/v1` path. |

A `<project>` is a name or an id. A name that matches two projects is refused: use the id.

## Examples

```bash
kepler projects
kepler team OpenVidia | jq '.members | length'
kepler tools goal
kepler call list_goals '{"projectId": "..."}'
kepler ask OpenVidia "Which tasks are open?"
printf '%s' '{"name":"zz-trial"}' | kepler post /api/v1/projects -
```

## What it never does

- It never prints a credential. Values under credential-shaped keys come back as `[redacted]`.
- It never starts a plan. Running an order is a separate, explicit call.
- It has no command that deletes by itself. `kepler delete <path>` does exactly what the path says,
  so read the path first.
