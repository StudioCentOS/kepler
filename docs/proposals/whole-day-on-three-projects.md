# A whole day on three projects

Status: tried twice on 2026-12-22 and not passed ([record](trial-day-2026-12-22.md)). It is the proof of point 10 of [decision 0030](../decisions/0030-many-projects-at-once.md)
([#382](https://github.com/autcir/kepler/issues/382)). The owner decides when it starts, which version is
installed for it, and whether Herdr closes after it.

## The question

Can the owner work from morning to evening in Kepler alone, on three projects at the same time, and find
every piece of work in the evening?

## The projects

| Project | Working branch | Why this one | Work for the day | What stays outside |
|---|---|---|---|---|
| Kepler | `dev` | Kepler works on itself, and its checks run in CI | two small issues of the backlog | merges to `main`, tags, releases |
| OpenVidia | `harness` | A smaller repository, of another kind | two small fixes, each with a test | `main`, `python`, `pages`, releases |
| er0s | `dev` | The largest repository, with the strictest rules | one document and one small fix with a test | `main`, its merge queue, its gate, its releases, every server |

The owner writes the tasks the evening before, in plain words, one message to the Orchestrator. At least
one task needs a yes from the owner, and at least one is known to be hard, so that a refusal is seen too.

## Before the start

Each line is checked and written down. One that is missing stops the start.

1. The program of [the section below](#the-program-of-the-day) is installed after the owner's yes, and its
   fingerprint is read again from the running process.
2. A backup of the database exists and was restored into an empty database, as in the same section. The vault
   key is in the secret store of the machine.
3. The working branch of all three projects is written in their details in Kepler, as in the table. If one is
   empty the day does not start. OpenVidia has no `dev`, and none is made. A project whose branch is not on the
   remote does not start.
4. Each project has a new clone for Kepler alone: on its working branch, where it stays, clean, with
   `origin`. The folders in use today are not moved and not used: they are on other branches, where Kepler
   does not start. For er0s this also excludes the copy of its coordinator. The clones are
   made when the owner has said yes to the day, not before. Each one gets [its own block](#the-block-in-each-clone),
   tried without sending anything.
5. The working branch of each project accepts a push from the owner's account, and `gitleaks` is on the
   machine. The protections of Kepler and OpenVidia were read on 2026-12-22 and are not changed. Only the owner changes them.
   - Kepler, `dev`: no pull request and no check is asked. Force pushes and deletion are refused.
   - OpenVidia, `harness`: the same, for administrators too. So accepted work is saved with an ordinary push,
     without a pull request. Each push starts the six checks of its CI, which publish nothing. They are read
     after the push, and a red one is work for the lead. `main` asks for a pull request and those checks:
     Kepler does not go there.
   - er0s, `dev`: a push starts no workflow. They start from `main`, which only its signed queue moves. Kepler
     pushes `dev` there and nothing else: it never touches `main`, and never starts the queue, the gate or a
     release.
     The clone keeps this rule by itself, with the block below and the hooks of the repository
     (`core.hooksPath` set to `.githooks`, which a new clone does not have).
6. The free models answer. A gateway that other programs use at the same time has no place left for the
   three leads: on 2026-12-22 a gateway with three places refused all of them.
7. The release of er0s that is under way has ended, and every other session on the three projects is still,
   inside or outside Herdr.
8. Herdr stays installed with its configuration as it is. Its sessions are closed, not removed.
9. The starting point is written down: the head of the working branch of each project, here and on the remote, and the
   list of open work.

## The program of the day

It is a trial build, not a release: no tag, no merge.

| Part | From | SHA-256 |
|---|---|---|
| Server, `kepler-api` | commit `07f5b45`, stored by CI, five checks green | `c859c8d6eefca8ed12da0cce017447ff1e786502e9d3828ec2443db91f3eb726` |
| Page, `desktop/out/web` | commit `6507740`, five checks green | `c01fd903059c42739aa73ea851c592feefde120bca83e15e52cdd91b7c819bd9` |
| Starter, `scripts/start-local.sh` | commit `6507740` | `e09e87d928211485075a658ddbb3c1a2ebcfa829d9bfbee3d8fd901cd4c4c56d` |
| Program of today, to go back to | built on 2026-12-21 in a folder on `a2982ec` | `f847066ceaa5e1a2f86c514944a222cf75db92eebe8cffa70f03a2be8489cf5a` |

After `07f5b45` nothing changed in the server or in the migrations. The sum of the page is that of the list
`find . -type f | LC_ALL=C sort | xargs sha256sum`, read inside its folder. The day is done in the browser: the
0.6.0 window carries its own older page, and has not been tried with this server.

To install:

1. Stop `kepler-ui` and `kepler-api`, so that nothing is written during the backup.
2. Copy the database with the tools of its own container. The tools of the system can be newer than the
   database, and then the restore fails: seen on 2026-12-22 with version 18 against 16.

   ```bash
   umask 077
   docker exec kepler-local-pg pg_dump -U kepler --format=custom --no-owner kepler > kepler-before.dump
   docker exec kepler-local-pg createdb -U kepler kepler_before
   docker exec -i kepler-local-pg pg_restore -U kepler --no-owner --exit-on-error -d kepler_before < kepler-before.dump
   ```

   The two databases must have the same tables, the same rows and migration 80. A second copy of the file goes
   on another disk.
3. Put the three parts in a folder of their own, with the same paths as in the repository. The program of today
   stays where it is.
4. Give `kepler-api` and `kepler-ui` a drop-in, `day.conf`, that empties `ExecStart` and points it at the starter
   of that folder, then `daemon-reload` and start.
5. Read `/ready`, the migration (81) and the sum of `/proc/<pid>/exe` of both units.

To go back to the version of today:

1. Stop both units. In both `day.conf` leave only `Environment=KEPLER_PG_DATABASE=kepler_before`, without
   `ExecStart`: the units start the program of today again, on the copy.
2. `daemon-reload`, start, then read `/ready`, the migration (80) and the sum of the running program.

The database of the day is kept, not deleted: chats, runs and tasks of the day are only there. The code is not in
it, it is on the working branches. The program of today does not start on the database of the day, because it does
not know migration 81: the copy is needed, not a precaution. Tried on 2026-12-22 on throwaway databases with
these two programs: the refusal, the restore and the sign-in after it. The drop-ins have not been tried.

## The block in each clone

Kepler runs git with the hooks of the repository switched off, so that a worker cannot make it run a file. A
`pre-push` in `.githooks` therefore stops a person and an agent in a shell, but not Kepler. A hook written in the
configuration of the clone stops both. It was tried with git 2.56, and an old git does not know it: the dry run below shows it. This file goes outside the work tree, in the
`.git` folder of the clone, as `only-branch.sh`, executable:

```sh
#!/bin/sh
only=$(git config --local --get kepler.onlyBranch) || only=
while read -r _ commit ref there; do
  case "$commit" in *[!0]*) deletes= ;; *) deletes=1 ;; esac
  if [ -z "$only" ] || [ -n "$deletes" ] || [ "$ref" != "refs/heads/$only" ]; then
    echo "Refused here: only ${only:-nothing} leaves this clone, not $ref." >&2
    exit 1
  fi
  case "$there" in *[!0]*) ;; *) continue ;; esac
  git merge-base --is-ancestor "$there" "$commit" 2>/dev/null && continue
  echo "Refused here: this push would drop commits of $ref." >&2
  exit 1
done
```

```bash
git config --local kepler.onlyBranch dev          # harness in OpenVidia
git config --local hook.only-branch.command "$PWD/.git/only-branch.sh"
git config --local hook.only-branch.event pre-push
git config --local core.hooksPath .githooks       # er0s only
```

Then, with `git push --dry-run` and an empty commit that is dropped afterwards, both as a shell and with
`-c core.hooksPath=/dev/null` as Kepler does: the working branch passes; `main`, a new branch, a tag, a deletion
and a push that drops commits are refused. This was tried on 2026-12-22 on a throwaway repository, also from the
copy of a worker, which reads the same configuration.

Two limits. `git push --no-verify` skips the block: Kepler never uses it, a shell could. An agent in a chat has a
clone of its own without the block: this is why there is none in er0s during the day. The commit checks of er0s
do not run on Kepler's commits either, so each order for er0s names them among its checks.

## The day

| When | What |
|---|---|
| Start | One message to the Orchestrator with the tasks of the three projects |
| Every two hours | The measures below are read and written down |
| Midday | The page is closed for half an hour, then opened again on another project |
| Afternoon | The server is restarted once while a worker is busy |
| All day, in er0s | Only work that starts from an order. No agent in a chat or in a terminal, which would push from its own shell |
| Evening | The final list for the owner, then the answer to the question above |

An agent paid by use is never chosen. At most three agents work at the same time, and builds run in CI.

## What is measured

| Measure | Where it is read | Passes when |
|---|---|---|
| Work lost | Every order of the day, against the working branch and the kept copies | 0: each one is on the remote working branch, or shown with its folder |
| Work only on this machine | Alerts and runs | Each one has a folder and a reason |
| Agents at the same time | The line of places | Never more than 3 |
| Work begun without help | Orders that started from the first message | At least 8 in 10 |
| Accepted and proven | Runs without "not proven" | Written down, with no limit |
| Accepted, not proven | Runs with "not proven" | Counted apart, with title and reason. No release calls them proven |
| Refused by a check or a review | Runs | Written down, with the reason |
| Wrong accepts | The owner or the coordinator reads each diff in the evening | 0 |
| Requests in the one list | Inbox | Only releases, money, customers, deletions |
| Work done without a yes that needed one | The diffs and the remote services | 0 |
| Stopped by the project switch | Answers and terminals before and after | 0 |
| Times back to Herdr | A note each time, with the reason | 0 |
| Memory of the machine | The user's systemd, once every two hours | No agent takes down another |

The final list has three counts that are never added together: accepted and proven, accepted but not proven,
not accepted. Only a test that failed on work broken on purpose makes a change proven. A compiler or a missing
tool that fails does not, so changes in a compiled language can often be not proven.

The day passes when every line with a limit is inside it. One lost piece of work is enough to fail.

## How to go back to Herdr

This takes a few minutes and can be done at any time of the day. Nothing in the three repositories depends
on Kepler: the work is ordinary commits on the working branch.

1. Give no new order. Let the workers finish, or press Stop.
2. Read the runs of the day and the alerts. For each line "only on this machine", open the folder it names.
   Commit what is good on the working branch, scan it and push it. Delete no copy.
3. Compare the working branch here and on the remote for each project: they must be the same commit.
4. Copy the tasks still open, and the requests that wait for an answer, into the handoff of each project.
5. Open Herdr in the same three folders and start the agents there with that handoff.
6. Kepler stays on for reading. Its version is changed only by the owner, as in
   [the program of the day](#the-program-of-the-day).

Go back at once, without waiting for the evening, if work is lost, if something is pushed to a branch other
than the working branch of its project, if a secret leaves the machine, or if something reaches a customer without a yes.

## After the day

The record of the day goes in this folder with the measures. If it passes, the owner decides about Herdr and
the next projects join one at a time. If it does not, each failure becomes an issue with the way to see it
again, and the day is repeated.
