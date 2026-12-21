# Handoff, 2026-12-21 evening

Follows [HANDOFF-2026-12-21.md](HANDOFF-2026-12-21.md), which still holds for everything not named here.
The machine restarted at 17:31; nothing ran on Kepler between 09:54 (#357) and this session.

## State at the end of the session

| Item | State | Proof |
|---|---|---|
| `main` | `dd21eb8` (#359) | `git log -1 origin/main` |
| `dev` | `3300cc5` (#358) | `git log -1 origin/dev` |
| Remote branches | only `main` and `dev` | `git ls-remote origin 'refs/heads/*'` after each merge |
| Production API | binary built from `dd21eb8`, running | sha256 of `/proc/<pid>/exe` equals the built file (`b1da716e…`); `auth/status` answers 200 |
| Production web and landing | unchanged | no change under `desktop/src` or `landing` since #349 |
| Desktop app | unchanged | the app bundles no API binary (`desktop/electron-builder.cjs`) and its interface did not change |
| Migrations | none ran | `git diff --name-only 8da99fc dd21eb8 -- migrations` is empty |

Before the restart: a custom-format dump of the production database next to the earlier ones, and the
previous binary kept as `kepler-api.prima-8da99fc-<date>` beside the live one.

## What shipped

**An order without a `verify:` command is refused when the plan is shown (#358, released by #359).** The
dispatcher (`plan_for_orders`) refuses such an order, but `validate_order` accepted it. The plan streamed
as valid, the card offered **Launch workers**, and the launch answered 502; the only feedback was a toast
that disappears. Now the validator reports a `verify` violation, the correction round asks the model for
the command, and the card shows the plan as rejected. The smoke fixture `scripts/fake-model-server.py`
writes a verify command.

Proof: the new test `rejects_an_order_without_a_verify_command` fails on the old code and passes; on a
scratch instance the old fixture produced `Rejected: The order has no verify: command…` with no launch
button. Not seen on production: that needs a real Orchestrator answer without the command.

## The run card that did not refresh (open item 8 of the morning)

Not reproduced. On a scratch instance (own test database, fake model, worker engines replaced by a stub
that exits 127), a manual launch moved the card from Working to Failed within 8 s, and the run activity
streamed, with no reload. The morning's observation came from a plan launched by `/swarm` with real
workers, where the card may start from the plan's own tasks (`artifact.tasks`) instead of the launch
response. That path is the one left to try; the row stays in the backlog.

## Found and not fixed

- A refused launch is told only by a toast: the card stays on "Your decision" with nothing on it.
- A failed worker shows `exit code Some(127)`: Rust debug text reaches the card.
- The run activity lists "Worker started" twice for one worker.

## Procedures learned tonight

1. **`scripts/test-db.sh start <name>` on a running session recreates the container**, with a new port and
   an empty database. Run it once, keep the `DATABASE_URL` it prints, and read the port again with
   `docker port` before reusing it. Two restarts tonight lost the test account that way ("Invalid
   credentials").
2. **A scratch API that must survive a restart** needs `KEPLER_VAULT_KEY_FILE` pointing at a throwaway key
   file; `KEPLER_ALLOW_EPHEMERAL_VAULT=1` makes a new key at every start.
3. **Workers without spending a quota:** set `KEPLER_OPENCODE_BIN`, `KEPLER_CLAUDE_BIN` and
   `KEPLER_CODEX_BIN` to a stub that exits 127. The fake order asks for an OpenCode free model, and those
   share one quota across all models.
4. **Attaching a folder from a browser test:** `POST /api/v1/repositories/attach-local` with
   `{projectId, localPath}` and the `x-kepler-client: 1` header; without the header the API answers 403.

## Left as found

- The local instance units `kepler-api` and `kepler-ui` are disabled and did not start after the
  restart. They were not started: the owner decides whether the local instance should run.
- The open items of the morning (default branch and 0027, required pull request, sqlx 0.9, real sign-in
  check, `npx`, private copy, roadmap) are unchanged.
