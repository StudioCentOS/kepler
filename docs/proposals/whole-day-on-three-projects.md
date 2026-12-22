# A whole day on three projects

Status: plan, not started. It is the proof of point 10 of [decision 0030](../decisions/0030-many-projects-at-once.md)
([#382](https://github.com/autcir/kepler/issues/382)). The owner decides when it starts, which version is
installed for it, and whether Herdr closes after it.

## The question

Can the owner work from morning to evening in Kepler alone, on three projects at the same time, and find
every piece of work in the evening?

## The projects

| Project | Why this one | Work for the day | What stays outside |
|---|---|---|---|
| Kepler | Kepler works on itself, and its checks run in CI | two small issues of the backlog | merges to `main`, tags, releases |
| OpenVidia | A smaller repository, of another kind | two small fixes, each with a test | releases |
| er0s | The largest repository, with the strictest rules | one document and one small fix with a test | its release chain, its merge queue, every server |

The owner writes the tasks the evening before, in plain words, one message to the Orchestrator. At least
one task needs a yes from the owner, and at least one is known to be hard, so that a refusal is seen too.

## Before the start

Each line is checked and written down. One that is missing stops the start.

1. The version that has decision 0030 is installed by the owner, with its CI green.
2. A backup of the database and of the vault key exists, and its restore was tried ([backup](../backup.md)).
3. Each project has a folder for Kepler alone: a clone on `dev`, clean, with `origin`. A folder on another
   branch is left as it is by Kepler, and the work then stays in its copy and is marked as not safe. The
   folders in use today are on other branches, so they do not serve for this.
4. `dev` of each project accepts a push from the owner's account, and `gitleaks` is on the machine. For er0s
   the owner of its queue says first whether a push to `dev` starts anything. If it does, er0s works without a remote for the day.
5. The free models answer. A gateway that other programs use at the same time has no place left for the
   three leads: on 2026-12-22 a gateway with three places refused all of them.
6. No other agent works in the three projects, inside or outside Herdr.
7. Herdr stays installed with its configuration as it is. Its sessions are closed, not removed.
8. The starting point is written down: the head of `dev` for each project, here and on the remote, and the
   list of open work.

## The day

| When | What |
|---|---|
| Start | One message to the Orchestrator with the tasks of the three projects |
| Every two hours | The measures below are read and written down |
| Midday | The page is closed for half an hour, then opened again on another project |
| Afternoon | The server is restarted once while a worker is busy |
| Evening | The count of the work, then the owner's answer to the question above |

An agent paid by use is never chosen. At most three agents work at the same time, and builds run in CI.

## What is measured

| Measure | Where it is read | Passes when |
|---|---|---|
| Work lost | Every order of the day, against `dev` and the kept copies | 0: each one is on the remote `dev`, or shown with its folder |
| Work only on this machine | Alerts and runs | Each one has a folder and a reason |
| Agents at the same time | The line of places | Never more than 3 |
| Work begun without help | Orders that started from the first message | At least 8 in 10 |
| Accepted and proven | Runs without "not proven" | Written down, no limit: it says how much to trust the checks |
| Refused by a check or a review | Runs | Written down, with the reason |
| Wrong accepts | The owner or the coordinator reads each diff in the evening | 0 |
| Requests in the one list | Inbox | Only releases, money, customers, deletions |
| Work done without a yes that needed one | The diffs and the remote services | 0 |
| Stopped by the project switch | Answers and terminals before and after | 0 |
| Times back to Herdr | A note each time, with the reason | 0 |
| Memory of the machine | The user's systemd, once every two hours | No agent takes down another |

The day passes when every line with a limit is inside it. One lost piece of work is enough to fail.

## How to go back to Herdr

This takes a few minutes and can be done at any time of the day. Nothing in the three repositories depends
on Kepler: the work is ordinary commits on `dev`.

1. Give no new order. Let the workers finish, or press Stop.
2. Read the runs of the day and the alerts. For each line "only on this machine", open the folder it names.
   Commit what is good on `dev`, scan it and push it. Delete no copy.
3. Compare `dev` here and on the remote for each project: they must be the same commit.
4. Copy the tasks still open, and the requests that wait for an answer, into the handoff of each project.
5. Open Herdr in the same three folders and start the agents there with that handoff.
6. Kepler stays on for reading. Its version is changed only by the owner. To go back to an older
   version, restore the backup of point 2 into an empty database ([rolling back](../releasing.md)).

Go back at once, without waiting for the evening, if work is lost, if something is pushed to a branch other
than `dev`, if a secret leaves the machine, or if something reaches a customer without a yes.

## After the day

The record of the day goes in this folder with the measures. If it passes, the owner decides about Herdr and
the next projects join one at a time. If it does not, each failure becomes an issue with the way to see it
again, and the day is repeated.
