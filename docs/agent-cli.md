# Driving Kepler from a shell

`kepler` talks to a running control plane with the same API, the same session rules and the same
redaction as [`kepler-mcp`](../crates/mcp-server/README.md). An agent that can run a command can use
Kepler: no browser, no screen, no pointer to share. Every command prints JSON unless it says
otherwise, logs go to stderr, and a failed call exits with 1.

```bash
cargo build --release -p kepler-cli        # binary: target/release/kepler
```

## Sign in

Once, in a terminal:

```bash
kepler login --url https://your-kepler.example.com
```

It asks for the email and the password (typing hidden), signs in, and keeps the address and the
session in `~/.config/kepler/cli.json` (mode 600), the way `gh` does. Every later command uses it;
`kepler logout` removes it. The session lasts a few days: when a command answers 401, run `kepler login`
again.

To choose the credential yourself, set `KEPLER_API_URL` and one of these; they win over the saved
session. They are the same variables `kepler-mcp` reads.

| Variable | Meaning |
|---|---|
| `KEPLER_API_URL` | The API origin, default `http://127.0.0.1:8080`. Plain `http` only to a loopback address. |
| `KEPLER_API_TOKEN` | A session token, or the agent token of this machine, which opens only the Roadmap. |
| `KEPLER_AGENT` | The name of this agent on the Roadmap, for example `t6`. |
| `KEPLER_EMAIL`, `KEPLER_PASSWORD` | Signs in and keeps the session in memory. |

`kepler login --token-file <path>` writes only the token to a new file (mode 600) instead, for a
secret store. A runner service token does not work here: those are for runners only.

## Commands

| Command | What it does |
|---|---|
| `kepler whoami` | The account, organization and role of the session. |
| `kepler projects [--json]` | Name, id and status of every project. |
| `kepler team <project>` | The team of a project: members, roles, budgets. |
| `kepler brain <project>` | The Brain notes of a project and of its agents. |
| `kepler ask <project> <message...> [--model <id>] [--json]` | Sends a message to the Orchestrator and prints the answer. A plan is shown, never started. |
| `kepler do <project> <message...> [--model <id>]` | Hands the work to the chat of the project, where Claude Code does it in its own copy. Returns as soon as it began; the work is in the chat of Kepler, and where there is a screen the desktop app opens on that conversation |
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
