# Decision records

One file per decision that changes the architecture, the data model or the public contract. A
decision that is replaced keeps its file and gains a `Superseded by` line.

| Record | Status | Decision |
|---|---|---|
| [0001](0001-one-repository.md) | Accepted | One repository, one backend, one database |
| [0002](0002-rust-owns-the-domain.md) | Accepted | Rust owns domain state; the web client owns presentation |
| [0003](0003-session-transport.md) | Proposed | HttpOnly cookie sessions for the browser, bearer for API clients |
| [0004](0004-license.md) | Accepted | Apache-2.0 |
| [0005](0005-autonomous-engineering-architecture.md) | Accepted | Autonomous Engineering Environment architecture, Herd upstream integration, and Universal Agent Runtime |
| [0006](0006-kepler-consolidation-and-k12-k20.md) | Accepted (0001 supersedes the split) | Consolidation into one repository: desktop UI in `desktop/`, `herdr`, Electron Rust sidecar, K12–K20 engines |
| [0007](0007-kepler-is-the-product.md) | Accepted | Kepler is the product; the work plan is Proposed |
| [0008](0008-cli-launch-profiles.md) | Accepted | CLI launch profiles |
| [0009](0009-swarm-board.md) | Accepted | A swarm board of our own |
| [0010](0010-commands-are-skills.md) | Accepted | A command is a skill, not a table in the app |
| [0011](0011-browser-is-a-permissioned-tool.md) | Accepted | The browser is a permissioned tool, not a default |
| [0012](0012-brain-is-the-home.md) | Superseded by 0013 for the home | The Brain is the home; one Orchestrator owns agents and verticals |
| [0013](0013-orchestrator-chat-is-the-home.md) | Accepted | The Orchestrator chat is the home; the Brain is its memory |
| [0014](0014-one-maintainer-merge-rule.md) | Accepted | One maintainer merges their own pull request after a recorded self-review |
| [0015](0015-project-team-and-run-pinning.md) | Accepted | A project owns a team; a run pins a team version; the reviewer is a role |
| [0016](0016-affectui-vendored.md) | Accepted | affectUI components are vendored files with a hash manifest, not a dependency |
| [0017](0017-animated-agents.md) | Accepted | bot-avatars, thinking-orbs and border-beam are runtime dependencies for the agent surfaces |
| [0018](0018-lessons-from-reviews.md) | Accepted | A failed review writes a draft lesson; a person makes it a rule |
| [0019](0019-migrations-gate.md) | Accepted | A migration merges on a mechanical gate and destroys data only with the owner's word |
| [0020](0020-automations-are-orders.md) | Accepted | An automation is a scheduled order with a visible outcome |
| [0021](0021-orchestrator-model-endpoint.md) | Accepted | The Orchestrator speaks one configured OpenAI-compatible endpoint |
| [0022](0022-rust-only.md) | Accepted | Kepler ends as Rust only: one process, one database, the interface in Rust |
| [0023](0023-scoped-brain-is-canonical.md) | Accepted | Scoped Brain entries are the canonical store; the four legacy stores are migrated and dropped |
| [0024](0024-owner-brain-single-vault.md) | Accepted | The owner Brain is one personal vault imported into the owner scope, not a second store |
| [0025](0025-cloud-section.md) | Accepted | Cloud sidebar section; first slice read-only OVH status and configuration |
| [0026](0026-cloud-store.md) | Accepted | Organization-scoped cloud store: resources, sealed credentials, GCP projects and deploy jobs |
| [0027](0027-main-and-dev.md) | Accepted | Two long-lived branches: `dev` integrates, `main` holds released code |
| [0028](0028-one-working-branch.md) | Accepted | One working branch, `dev`; each agent works in its own copy of it |
| [0029](0029-doctrine-in-the-brain.md) | Accepted | One doctrine in the organization Brain, served to every agent as `kepler_read_doctrine`; the vault importer |
| [0030](0030-many-projects-at-once.md) | Accepted | Every project stays at work: the view is not the work, one limit of agents for the machine with a visible line |
| [0031](0031-kepler-plugins.md) | Accepted | Parts of Kepler that are plugins; Cloud is the first and leaves the fixed sidebar |
| [0032](0032-ten-rules-for-several-agents.md) | Accepted | Ten rules for several agents, and where Kepler holds each one |
| [0033](0033-browser-plugin.md) | Accepted | The Browser plugin: listed sites, three levels, no password typed by an agent |
| [0034](0034-kepler-host.md) | Accepted | Kepler reaches another server through a key that can only ask |
| [0035](0035-kepler-keys.md) | Accepted | The keys of the servers belong to another account, and a restart asks for a password |
| [0036](0036-deleting-an-account.md) | Accepted | A deleted account leaves the work and no trace of the person |
| [0037](0037-server-backup.md) | Accepted | A backup counts only after it was restored |
| [0038](0038-cloud-costs.md) | Accepted | A cost is written by a person or read from the bill, and an estimate says so |
| [0039](0039-one-voice.md) | Accepted | One voice for the computer, in Rust, that asks before what cannot be undone |
| [0040](0040-a-plan-lives-in-its-answer.md) | Accepted | The Plans page reads the plans of the chat; deleting marks them, and the orders can change until they start |
| [0041](0041-the-library-is-files.md) | Accepted | Skills and prompts are the files of the machine, never a copy |
| [0042](0042-a-lesson-is-proved-by-a-review.md) | Accepted | A later review that passes proves a lesson; a person keeps it |
| [0043](0043-the-owner-s-rules-stay-in-their-files.md) | Accepted | The Orchestrator reads the owner's rules from their files and asks what was decided |
| [0044](0044-one-page-for-every-agent.md) | Accepted | One page lists who works, who waits for the owner and what is done, terminals included |
| [0045](0045-a-brain-beside-is-asked.md) | Accepted | A Brain that lives elsewhere is asked at every search and never copied |
| [0046](0046-a-defect-of-a-product-becomes-an-order.md) | Proposed | Kepler reads the faults a product found in itself, repairs them on the usual path; the product closes them after the release |
| [0047](0047-the-app-signs-in-as-the-owner.md) | Accepted | The credential of a computer opens the account of the person its server belongs to, so the app and the page are one |
| [0048](0048-a-worker-is-closed-in.md) | Accepted | A worker runs behind a fence it cannot open |
| [0049](0049-one-board-over-every-project.md) | Accepted | The task board opens on every project; done needs a proof; a private project is there for no agent |
| [0050](0050-a-credit-that-does-not-run-out.md) | Accepted | Kepler counts a cloud credit itself, starts only what fits, and stops everything at the part to keep |
| [0052](0052-one-browser-with-er0s.md) | Accepted | On the computer of a person, the Browser plugin uses the er0s browser with the account they pick; a server keeps the empty one |
| [0053](0053-in-progress-means-somebody-is-at-work.md) | Proposed | In progress means that somebody is at work: work that lost its server or its terminal stops and says why |
| [0054](0054-a-request-is-closed-with-a-proof.md) | Proposed | The owner's requests are cards of the board; an agent closes one only with what it saw, where and on which machine |


Template:

```markdown
# NNNN: Title

- **Status:** Proposed | Accepted | Superseded by NNNN
- **Date:** YYYY-MM-DD

## Context

## Decision

## Consequences
```
