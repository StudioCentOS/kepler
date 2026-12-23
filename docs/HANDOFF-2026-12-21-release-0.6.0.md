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
- **0.6.0 is published** (Latest) from the tag on `86093f2`. The AppImage, installed with `scripts/install.sh`, and the
  `.deb`, installed with apt on Debian 13, were opened up to the sign-in before publishing. On a minimal Debian the
  `.deb` also needs `libgbm1` and `libasound2t64`: the release notes say so, `dev` has the fix and a check.
- On the owner's Arch machine the menu icon opens the 0.6.0 AppImage in the signed-in workspace. The build it replaced
  is still beside it: removing `~/.local/opt/kepler/current` goes back to it.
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

- Two programs were installed as `kepler-desktop`, and the spoken-command one had replaced the launcher of the app. It is
  `kepler-desktop-control` now, and `scripts/check-repo.mjs` refuses two programs with one name.
- `scripts/arch-package.sh` makes the Arch package from the released AppImage, and `scripts/release-stage.sh` adds it
  to the draft. Checked with 0.6.0: pacman installs it, and in it a test account signed in and got an answer in a
  project. 0.6.0 itself has no Arch package.
- An order with `model: auto` can take the model TeamSwarm finds alive (`KEPLER_TEAMSWARM_CHOOSES=1`, off by default).

## Open

- The doctrine is on in Claude Code and off in OpenCode until the HTTP service of `kepler-mcp` runs there: OpenCode
  starts one process of about 30 MB for every folder it opens and keeps it.
- #368: not yet switched on or tried with a real order.
- The mailbox of mission grants sits in a fixed folder of `/tmp`: a second user of the machine gets a 500.
- #367 was not started.
- The files behind the doctrine are read again only when someone runs the import.
- The last step of the Google sign-in and the npm account need the owner.
