# Handoff: release 0.6.0 (night of 2026-12-21)

## What changed

- **#373, one working branch.** Sessions, direct conversations and Brain plan steps work in one reused
  clone per agent; an order of the swarm, and a workspace opened from a task, get a clone of their own
  with no remote. Kepler adds no branch and no worktree to a project
  ([decision 0028](decisions/0028-one-working-branch.md)). Worktrees made by earlier versions keep
  working, and so does a conversation that began in one.
- **#369, one doctrine.** `GET /api/v1/brain/doctrine`, the tool `kepler_read_doctrine` of `kepler-mcp`, and
  `import-brain doctrine <file.md>...` ([decision 0029](decisions/0029-doctrine-in-the-brain.md)). The
  files stay the source.
- **#370, the vault importer.** `import-brain vault <folder>`, as decision 0024 describes. Notes arrive
  as drafts, so no prompt includes them. The import itself ran on the owner's machine only.

## The 43 saved branches

Forty are closed: their patches are in `dev`, or their pull request was merged, or their feature was
rewritten. Three stay out by the owner's choice or because they no longer apply: `lavoro/ui-rune` (a new
dependency for a second interface), `ablation-state` (notes of an old audit), and
`lavoro/tutto-dinamico`, whose "Why" button on an answer was written for the Node server and has to be
built again in Rust.

## State

- `main` is `da4ba9e` (#375), five checks of five green. The production API and `kepler-mcp` run that commit;
  no migration, and the interface did not change.
- The packages are not built until the owner puts the tag `v0.6.0` on `da4ba9e`. Then come the CircleCI
  `release` job, `scripts/release-stage.sh v0.6.0 <job-id>`, a start of the AppImage, and publishing. A local
  guard refuses a tag from an agent.
- Checked live on a local instance: a direct conversation, an order of the swarm up to Merge, the doctrine read
  by Claude Code and by OpenCode, the interface at desktop and phone width. A Herdr terminal session was not
  checked live; `tests/herdr_sessions.rs` covers it.
- The default models had stopped answering. Production now uses `nemotron-3.5-super-vl-120b-a12b` for chat and
  review and `nemotron-3.5-lightning-30b-a3b` for workers, set in a separate, removable file.
- Run the test groups one after another. Four at once passed the 100 connections of the test database and the
  120 second limit of `guards`, and reported 28 failures that were not real.

## Open

- `kepler-mcp` takes about 30 MB, and the OpenCode service starts one for every folder it opens and keeps it: with
  a new folder for each order, memory fills up. The doctrine is on in Claude Code and off in OpenCode until
  Kepler serves its tools over HTTP, one process for all.
- #367, #368 and #371 were not started.
- The "Why" button, in Rust.
- The files behind the doctrine are read again only when someone runs the import.
- The last step of the Google sign-in and the npm account need the owner.
