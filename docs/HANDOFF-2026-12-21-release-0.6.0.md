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

## Open

- #367, #368 and #371 were not started.
- The "Why" button, in Rust.
- The files behind the doctrine are read again only when someone runs the import.
- The last step of the Google sign-in and the npm account need the owner.
