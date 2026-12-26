# Glossary

The words Kepler uses, in code, in the interface and in reports.

| Term | Meaning |
|---|---|
| **Control plane** | The Rust service (`crates/control-plane`, binary `kepler-api`) with its PostgreSQL database. It owns domain state and serves the Command Center. |
| **Command Center** | The React interface in `desktop/src/renderer/src/command-center`, the screen people use. |
| **Orchestrator** | The chat that reads a project, asks when a request is ambiguous and writes orders. It never edits code. |
| **Order** | The mandate for one worker: model, kind of work, the only files it may touch, files to read, one goal, numbered steps and checks. An order that leaves a choice open is refused. |
| **Worker** | The coding CLI that carries out one order in its own copy of the repository. |
| **Reviewer** | A second model that reads the diff against the order. It is never the model that wrote the change. |
| **Verify command** | The shell command of an order that must exit 0 before review. |
| **Run** | One dispatch of one or more orders, with its evidence. |
| **Card** | A task on the board. A card created by a run moves by itself as the run advances. |
| **Board / Live** | The two views of the tasks: columns by state, and who is working right now. |
| **Whiteboard** | The drawing of a project: pages of blocks, tables, pictures, pen lines, arrows and comments, with the pointers of whoever else has it open. Stored on the control plane; the Orchestrator adds to it with a `draw` action the owner confirms. |
| **Vault** | The notes of one scope of the Brain (project, team, agent or owner), shown as files and folders. A slash in a title makes a folder; `[[Name]]` links a note. |
| **Routine** | A prompt that starts by hand, on a clock or when a card changes, with a daily limit. It waits for approval unless told to launch by itself. |
| **Away summary** | What routines and workers did since the last visit. |
| **Conversation** | One thread of the chat. The model is given that thread and no other. |
| **Autonomy** | How much a chat turn may do by itself: **Review** waits for a click before orders start, **Turbo** starts the valid ones at once. Changes to Kepler itself always wait. |
| **Brain** | The notes, plans, memory and code graph of a project that a model receives with a request. |
| **Lesson** | A rule learned from a failure. Once approved it can become an automatic check. |
| **Vertical** | A specialist role (for example `v02-backend`) with its mission, skills and tool permissions. |
| **Governor** | The loop that carries a standing mandate, checks results and asks for authorization on protected operations. |
| **Skill** | A `SKILL.md` file an agent loads for a kind of work. |
| **Herdr** | The terminal multiplexer the runner drives to start and watch coding CLIs. |
| **Billing** | An organization's subscription to Kepler: one plan priced in Stripe, one subscription per organization, and invoices ingested from Stripe's signed webhooks. Money never flows through this code. |
