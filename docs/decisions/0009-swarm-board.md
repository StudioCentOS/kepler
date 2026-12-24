# 0009: A swarm board of our own

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

Kepler already runs several agents at once: `crates/swarm-engine` executes a dependency graph of
tasks in their own worktrees with a verifier and an integration branch, and
`desktop/src/server/brain/swarmOrchestrator.ts` selects specialists and runs them in parallel. What
neither has is a place where the agents and the person watching them meet: a worker cannot hand a
result to another worker, an author cannot be checked by a verifier that read the diff, and the user
cannot see any of it until everything has finished.

Antigravity's Swarm plugin solves exactly this, and its protocol is documented in
[`docs/architecture/antigravity-swarm-plugin.md`](../architecture/antigravity-swarm-plugin.md): an
append-only board of posts with sequence numbers, a roster with a read cursor per member, `@name` and
`@all` mentions, channels, and a panel that reads the files and draws the swarm. Its code is not ours
to copy, but the behavioral contract is.

## Decision

1. `crates/swarm-board` owns the board: the JSONL feed, the roster and its state, mentions, channels,
   unread counts and the mention graph. It has no transport, no transcript parsing and no UI.
2. Agents talk only on the board. One shared board per swarm, four tools for the agents
   (`post_message`, `read_board`, `swarm_wait`, `swarm`), and a worker that starts from a brief read
   from the board rather than from the coordinator's conversation.
3. The panel lives in the desktop React app, not in a sidecar process: Overview, Board, Members,
   Graph and Raw read the board through one route. A second process to serve a page we could render
   in the app is a cost with nothing to show for it.
4. The Overview starts from the coordinator's `plan.json` and the screenshots workers flag, which
   costs no model. A narrator member, which keeps a view current by spending turns, comes last and
   stays optional.
5. Nothing from Antigravity's source: the formats are reimplemented from observation, and the crate
   is tested on its own table of cases.

## Plan

1. **Board** (done): `crates/swarm-board`. Append and reopen, a torn last line, a corrupt line named
   by number, `since`, control posts, the mention table, channels, unread. 39 unit tests.
2. **Tools** (done): `post_message`, `read_board`, `swarm_wait`, `swarm` in one MCP server over
   stdio, `kepler-swarm-board`, where identity is the process (`--agent`, `--role`) and no tool
   argument can claim another name. 40 tests in the crate, one of which starts the binary and speaks
   JSON-RPC to it. The same four tools are also in the Brain's loop (`swarm_post_message`,
   `swarm_read_board`, `swarm_wait`, `swarm_status`), tested against the real binary.
3. **Runner** (done): `swarm-engine` opens the board, writes `plan.json`, gives each worker its brief
   as a post, and posts started, finished, rejected and integrated. Workers get `KEPLER_SWARM_DIR`
   and `KEPLER_SWARM_AGENT`. 16 tests.
4. **Panel** (done): five tabs in the desktop, reading `board.jsonl`, `members.json` and `plan.json`
   through two read-only routes. The Overview comes from `plan.json` and the screenshots workers
   flag, so it costs no model. The narrator stays out and optional.
5. **Browser and slash commands** (separate records): a command is a skill with
   `disable-model-invocation`, read into `model_invocable` (decision 0010). The browser as a tool for
   agents waits for its own decision (0011).

What is not done is the last mile of step 2: a worker launched by `swarm-engine` does not yet have
the MCP server in its CLI configuration, because the adapters have no field for it and each CLI
takes one differently. The server, the tools and the Brain path are proven; the engine-to-worker
MCP handoff is not.

## Consequences

- A swarm's state is a directory of files, so a run survives a restart and can be inspected with
  `cat`. The crate is the only code that writes them.
- `swarm-engine` keeps executing; it gains the posts, and its events become the board's feed.
- The board is not the control plane's database: it is per-swarm and local, like the worktrees it
  describes. Persisting a swarm in PostgreSQL is a later decision, when there is something to query
  across runs.
- The panel is read-mostly. The only writes from the UI are the ones the origin has: open a
  conversation and relay a note to the coordinator.

## Amended on 2026-12-24

The panel of step 4 was replaced on 2026-12-19 by a list of who is working, and is back with another
source. The runs the Orchestrator dispatches never opened a board (`board_dir` is `None` there), so the
panel had nothing to show. It now reads the events every run already records, in
`desktop/src/renderer/src/command-center/swarmScene.ts`: a run is a swarm, an order is a cell of the
hive, and the posts are the order, the hand-in, the check, the review and where the work ended up. The
scene is a function of the first N events, which is what lets the graph play back. A run also records
each order as it is sent (`order_sent`), without the launch settings of the worker, which can hold keys.
