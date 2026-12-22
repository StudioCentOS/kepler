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
rewritten. The owner dropped the other three on 2026-12-22: the trial of a second interface toolkit, the notes
of an old audit, and `lavoro/tutto-dinamico`, whose "Why" button on an answer is now in Rust. A verified
bundle on the owner's machine keeps them.

## State

- Production runs the API and `kepler-mcp` of `da4ba9e` (#375); no migration, and the interface did not change.
- Do not tag `da4ba9e`: its `Cargo.lock` was behind and `cargo build --locked`, which the Docker image uses,
  stops there. #377 fixes it, and `scripts/version.mjs` now reads the lock file in CI and on the tag.
- The commit to tag is `86093f2`, the merge of #377: `cargo metadata --locked` and `scripts/version.mjs` both exit 0
  on a clean copy of it.
- The packages are not built until the owner puts the tag `v0.6.0` there. Then come the CircleCI
  `release` job, `scripts/release-stage.sh v0.6.0 <job-id>`, a start of the AppImage, and publishing. A local
  guard refuses a tag from an agent.
- Checked live on a local instance: a direct conversation, an order of the swarm up to Merge, the doctrine read
  by Claude Code and by OpenCode, the interface at desktop and phone width. A Herdr terminal session was not
  checked live; `tests/herdr_sessions.rs` covers it.
- The default models had stopped answering. Production now uses `nemotron-3.5-super-vl-120b-a12b` for chat and
  review and `nemotron-3.5-lightning-30b-a3b` for workers, set in a separate, removable file.
- Run the test groups one after another. Four at once passed the 100 connections of the test database and the
  120 second limit of `guards`, and reported 28 failures that were not real.

## After 0.6.0, on `dev`

- "Why" on an answer: checked in a browser against a real answer, at desktop and phone width. The title of a private
  note is not stored, only counted.
- The model button named the configured model while Claude Sonnet was answering. Sending and showing now share
  `answeringModelId`.
- `kepler-mcp --http` answers every agent from one process. Its tests pass; it does not run as a service yet.
- Four routes that doubled others, and the empty tests of the runner, are gone.
- #371: the er0s roadmap is on a board of the owner's local Kepler, 17 goals and 79 cards, copied every hour by a
  script on that machine. The roadmap page stays the source until the owner decides otherwise.

## Open

- The doctrine is on in Claude Code and off in OpenCode until the HTTP service of `kepler-mcp` runs there: OpenCode
  starts one process of about 30 MB for every folder it opens and keeps it.
- #368: an order with `model: auto` is to ask TeamSwarm for the model, with the configured ones as fallbacks.
- #367 was not started.
- The files behind the doctrine are read again only when someone runs the import.
- The last step of the Google sign-in and the npm account need the owner.
