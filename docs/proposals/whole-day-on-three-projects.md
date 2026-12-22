# A whole day on three projects

Status: plan, not started. It is the proof of point 10 of [decision 0030](../decisions/0030-many-projects-at-once.md)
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

1. The version that has decision 0030 is installed by the owner, with its CI green.
2. A backup of the database and of the vault key exists, and its restore was tried ([backup](../backup.md)).
3. The working branch of each project is written in its details in Kepler, as in the table. OpenVidia has no
   `dev`, and none is made. A project whose branch is not on the remote does not start.
4. Each project has a new clone for Kepler alone: on its working branch, where it stays, clean, with `origin`. The folders
   in use today are not moved and not used: they are on other branches, where Kepler leaves the work in its
   copy and marks it as not safe. For er0s this also excludes the copy of its coordinator. The clones are
   made when the owner has said yes to the day, not before.
5. The working branch of each project accepts a push from the owner's account, and `gitleaks` is on the
   machine. The protections were read on 2026-12-22 and are not changed. Only the owner changes them.
   - Kepler, `dev`: no pull request and no check is asked. Force pushes and deletion are refused.
   - OpenVidia, `harness`: the same, for administrators too. So accepted work is saved with an ordinary push,
     without a pull request. Each push starts the six checks of its CI, which publish nothing. They are read
     after the push, and a red one is work for the lead. `main` asks for a pull request and those checks:
     Kepler does not go there.
   - er0s, `dev`: a push starts no workflow. They start from `main`, which only its signed queue moves. Kepler
     pushes `dev` there and nothing else: it never touches `main`, and never starts the queue, the gate or a
     release.
     GitHub does not show the protections of this repository on its present plan, so the first push to `dev`
     is looked at before the start.
6. The free models answer. A gateway that other programs use at the same time has no place left for the
   three leads: on 2026-12-22 a gateway with three places refused all of them.
7. No other agent works in the three projects, inside or outside Herdr.
8. Herdr stays installed with its configuration as it is. Its sessions are closed, not removed.
9. The starting point is written down: the head of the working branch of each project, here and on the remote, and the
   list of open work.

## The day

| When | What |
|---|---|
| Start | One message to the Orchestrator with the tasks of the three projects |
| Every two hours | The measures below are read and written down |
| Midday | The page is closed for half an hour, then opened again on another project |
| Afternoon | The server is restarted once while a worker is busy |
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
6. Kepler stays on for reading. Its version is changed only by the owner. To go back to an older
   version, restore the backup of point 2 into an empty database ([rolling back](../releasing.md)).

Go back at once, without waiting for the evening, if work is lost, if something is pushed to a branch other
than the working branch of its project, if a secret leaves the machine, or if something reaches a customer without a yes.

## After the day

The record of the day goes in this folder with the measures. If it passes, the owner decides about Herdr and
the next projects join one at a time. If it does not, each failure becomes an issue with the way to see it
again, and the day is repeated.
