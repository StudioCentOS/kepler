# Market audit, 2026-12-19

A read-only audit of everything under the Market: plugins, MCP servers, skills, agents and integrations. Every claim cites the file it comes from. Where a claim was read from code and not run, it says so. The first fixes ship with this document; the rest is the ordered plan at the end.

## What the Market is today

| Kind | Where the list comes from | Items | What Install does | Real? |
|---|---|---|---|---|
| Plugin, curated | Rust constant `CURATED_PLUGIN_CATALOG` (`store_core/catalog.rs`), with a hand-kept TypeScript copy in `desktop/src/shared/storeCatalog.ts` | 37 | Inserts one row in `store_plugins`. Downloads and runs nothing. A companion MCP, if declared, is inserted too. | A label. Only the workspace-action gate reads it. |
| Plugin, live | Open VSX search (2 or more characters) | up to 14 | Same row, category `language`. No VSIX handling exists. | A name in a table. |
| MCP, curated | `CURATED_MCP_CATALOG` | 21 | Inserts `store_mcp_servers`. A stdio entry is marked `connected` with no probe. | Configuration only. The command runs when someone presses Probe. |
| MCP, live | The official MCP registry search | up to 20 | Command is `npx -y <npm id>`, owner or admin only. | Same as above. |
| Skill, curated | `catalog.rs`, with bodies embedded | 10 | `POST /store/marketplace/install-skill` writes `skills_registry`, approved and enabled. | A real row. |
| Skill, live from GitHub | Two public skill repositories | 0 reachable | The Market always asks for source `all`, and GitHub is only fetched for a named source. | Dead path. |
| Skill, blueprints | A third list inside `SkillsMarketplaceView.tsx` | 6 | Writes a different table, `governor_skills`, and approves it automatically. | A real row, in the other table. |
| Agent, market | Markdown files on the host: `~/.agents/agents` and `~/.kepler/agent-sources/*` | machine dependent | Creates an agent with slug `catalog-…`, runtime `opencode`, the file as system prompt. | Real, persona only. |
| Agent, built in | The Orchestrator and twelve verticals, seeded by the server | 13 | Already installed. | Real. |
| Integration | Nine seeds in `integrations.rs` | 5 shown | Configure, test, disconnect. No install. | EROS, GitHub, OpenHands and MCP have real health probes. |

"Plugins 25" in the header is 20 seeded plugins plus 5 visible integrations. The states on the cards are derived: Native means `builtIn`, Needs setup means `setupRequired`, Installed means a row exists, Disabled means it was seeded disabled. None of them says the thing works.

## Built-in agents versus market agents

- **Built in:** the Orchestrator and verticals `v01-architecture` to `v12-release`. They exist from the first start, run on the roster the Orchestrator reads, and the Market only turns them on or off.
- **Market:** a catalog agent is a persona. Its slug starts with `catalog-`, so it cannot collide with a built-in one. It runs on the `opencode` runtime with its file as the system prompt.
- **Provider CLIs** (Claude Code, Codex and the rest) are not agents. They are the Herdr CLI profiles shown on their own tab.
- **The gap:** a market agent has no vertical. The Orchestrator prompt lists only workers that have one (`orchestrator/chat/roster.rs`), so a market agent is never offered to it by name. It runs as the anonymous first worker, or when an order names its id. The roster test assumes a key the UI never sets.
- **Overwrite:** reinstalling a `catalog-` slug replaces its instructions, which also hits agents a user created with that prefix.

## Incongruences

High:

1. Skill installs land in `skills_registry`, but the card's Installed flag read only the Governor's documents. A skill installed from the Market looked uninstalled. **Fixed here.**
2. The workspace-action gate looked for five plugin slugs that are not in the catalog, and told the user to enable plugins that do not exist. It only worked through the category fallback. **Fixed here:** real slugs and real names in the message.
3. Installed plugins, MCP servers and skills do not reach the agents that run. Herdr starts a session with no skills, MCP or plugins attached, and the `assigned_*` fields have no reader in dispatch. The team loadout only appends a plugin's name and description as text, and never an MCP.
4. The skill review gate can be bypassed. Import needs an admin review. The marketplace install path needs only a member, accepts a body from the client, and marks it reviewed and enabled. If the live fetch fails, the client's body is installed approved.
5. Seeded MCP slugs (`filesystem-workspace`, `memory-knowledge-graph`) differ from the catalog ones (`filesystem-mcp`, `memory-graph-mcp`), so the Market offers a second copy as not installed. Seeded stdio servers read `connected` with no probe.

Medium:

6. Setup depends on install order. A companion MCP is installed with the plugin from the Market, but never by the seed, and the detail sheet has no action to install it. A secret set before the companion exists is never mirrored to it.
7. One screen has five names: Market in the sidebar, Plugins in the navigation id, Customizations in the title and search, Plugins & Customizations in a dead header.
8. Agents appear twice: a group in the Market and the Agents hub, which is mounted in two places. The hub has nine tabs and its Market tab is a button back to the Market.
9. The hub said "13 coding CLI runtimes" while the catalog has more. **Fixed here:** it reads the count from the server.
10. Dead code: the themes and plugins tabs of the skills marketplace, two sub-views of Customizations, eight of nine integration descriptions, and the live GitHub skill path.
11. A live MCP found in the skills marketplace builds `npx -y publisher/name` and ignores the command the API returns.
12. The catalog exists twice, in Rust and in TypeScript, kept in step by hand.
13. Only one of four hook events ever fires; the UI offers all four.

Low: the agent catalog shows an empty list when the host gate answers 403; a built-in plugin can be deleted through the API; no decision record covers the Market and the glossary has no entry for it.

## Security gaps

- Probe runs `npx`, `node`, `uvx`, `python3` or `docker` on the server host with an unrestricted argument list. Only shell metacharacters are refused, so `python3 -c` and `docker run -v` pass. Owner and admin can set any such command, and a member can probe a curated one.
- Nothing is pinned. Curated commands use `@latest` or an unpinned `npx -y`. The skill hash is computed and never compared.
- The skill source allowlist covers whole organizations on any branch. The license is recorded as unknown.
- Agent files from disk become system prompts with no review.
- In favour: installs are audited, secrets are encrypted per record, marketplace fetches are checked against server-side request forgery, size-capped and do not follow redirects.

## What a good official marketplace has and this one lacks

Publisher verification and an official versus community tier. Pinned versions with a hash. A preview of the command and permissions before install, and a confirmation. Plugins that are real packages. Honest states: installed, configured, reachable, last probe time. Updates and uninstall with rollback. One catalog, one skill store, one screen name. Ratings and install counts. A remote agent catalog.

## Plan, in order

1. **Now (this change):** the fixes marked above, and this record.
2. **Trust:** a tier on every item (official, verified publisher, community) shown on the card. Pin curated MCP commands to a version. Refuse an unpinned live MCP until an owner confirms the exact command. Close the skill review bypass, and compare the hash.
3. **Honest state:** a stdio MCP is `configured` until a probe passes, then `connected` with the time. A card shows what it needs to work and whether that is present.
4. **Reach:** attach installed skills and MCP servers to the sessions Herdr starts, per agent, and test that a skill from the Market is visible to a running worker.
5. **One list:** generate the TypeScript catalog from the Rust one, merge the skill tables, name the screen Market everywhere, remove the dead tabs and paths.
6. **Agents:** give a market agent a vertical or a role the Orchestrator can read, and stop reinstall from overwriting a user's own agent.
7. **Official content:** replace labels that do nothing (Native entries with no consumer) with real integrations or remove them, and add the official skill and MCP sources with pins.
