# The orchestrator model, mapped onto Kepler

Status: D1 of the orchestrator model work. This document maps the operating model the owner
uses by hand (owner -> orchestrator -> workers) onto the code that exists in this repository,
names every gap, and gives the smallest change that closes it. It invents nothing: a row says
`EXISTS` only where a file and a symbol were read.

Reading order for anyone picking this up: this file, then `ARCHITECTURE.md`, then the crates in
the order listed in section 4.

## 1. The three layers, as they are today

| Layer | Who | In Kepler today |
|---|---|---|
| Owner | says what | `web/` and `desktop/` talk to `/api/v1`. A run carries the owner's goal (`runs.goal`). |
| Orchestrator | thinks, decides, writes orders, dispatches, supervises, reviews | `crates/control-plane/src/orchestrator/` has `orchestrate_run`: it reassigns a failed task to another agent, raises priority, and schedules a `workflow` retry. It does not write orders, dispatch workers, or review results. |
| Workers | execute exact orders, report | `crates/swarm-engine/` is the only component that runs workers: worktree per task, waves, file perimeter, retry, verification command, structured report. It is **not called by the control plane** (see gap G-0). |

The pieces that exist, verified by reading them:

- `kepler-swarm-engine` (`crates/swarm-engine`): `SwarmEngine::run` takes a `SwarmPlan`, groups
  `PlannedTask`s into waves, gives each task its own git worktree and branch, spawns the agent
  through `kepler-agent-runtime`, checks `git diff --name-only` against the task's `owned_paths`,
  runs an optional `verify_command`, retries, merges the succeeded branches, and returns a
  `SwarmReport` where every `TaskReport` carries `outcome`, `attempts`, `changed_files`,
  `worker_output` and `verify_output`.
- `kepler-swarm-board`: the shared message board written to `board.jsonl` / `members.json`.
- `kepler-agent-runtime`: spawn, observe, stream output, interrupt, terminate, kill switch, exit code.
- `kepler-agent-adapters`, `kepler-agent-discovery`: per-CLI invocation and capability tiers.
- `crates/control-plane/src/workflow`: durable executions with `approval_required`,
  `approved_by`, `attempt`, `max_attempts`, `timeout_seconds`, `claim`, `recover`, idempotency key.
- `crates/control-plane/src/brain`: decisions, lessons, organization entries, search.
- `crates/control-plane/src/swarm`: runs, tasks (with `depends_on`, `priority`, `acceptance_criteria`),
  evidence (`commit_sha`, `commands`, `exit_codes`, `passed`), memory, SSE event stream.
- `config/lessons/checks.yaml`: machine checks derived from lessons. The role prompts of the twelve
  verticals live in `crates/control-plane/src/agents/models.rs`.
- `crates/runner`: the Herdr transport (worktree list/create, agent start, pane read, agent wait,
  kill switch) used by the desktop app.

Names that are not what section 3 of the request assumes: there is no `orchestrator` crate and no
`brain` crate and no `workflow` crate. `orchestrator`, `brain`, `swarm` and `workflow` are modules
of the `kepler-control-plane` crate. The four P0 problems named in the request ("HERDR_AGENT
empty, shared working directory, QA ignoring worker exit codes, no fencing") are **not written in
`ROADMAP.md`**: `grep -n "HERDR_AGENT\|fencing" ROADMAP.md` returns nothing. Where those problems
really live is recorded in the `G-*` gaps below, from the code.

## 2. Rule by rule

Status values: `EXISTS` (a symbol does it today), `PARTIAL` (part of it exists, part missing),
`GAP` (nothing does it).

### 2.1 An order is a contract with no choices

| Rule | Today | Status | Smallest change |
|---|---|---|---|
| Order shape `model / kind / files / read / GOAL / steps / CHECK` | `PlannedTask { id, prompt, owned_paths, depends_on }` in `swarm-engine/src/plan.rs`. The perimeter exists, the rest of the contract does not. | `PARTIAL` | New `orders` module in `control-plane/src/orchestrator`: `Order { model, kind, files, read, goal, steps, check }` plus a parser for the front-matter shape. |
| Validator refuses an order with no numbered step, no CHECK, or with choice-leaving words ("consider", "if you want", "choose", "eventually", "evaluate") | Nothing parses an order, so nothing validates one. | `GAP` | `validate_order` in the same module, returning one error per rule; route `POST /api/v1/runs/{id}/orders/validate` (D2). |
| One step = one action = one file | No steps exist. | `GAP` | Validator rule: each numbered step must name exactly one path from `files`; a step naming none or two is refused. |
| Every name already exists or is given in the order | Nothing. | `GAP` | Validator collects identifiers that look like paths/symbols in the steps and refuses those that are neither in `files`, nor in `read`, nor already in the repository (the run's project has `repositories.localPath`). |
| The system adds fixed rules, project rules and lessons by itself | `config/lessons/checks.yaml` lists checks, the vertical prompts live in `agents/models.rs`, `brain` stores decisions and lessons. Nothing assembles them into a mandate. `SwarmEngine::build_prompt` appends only the perimeter and the previous rejection. | `PARTIAL` | `render_mandate(order, rules, lessons, file_contents)` in `orders`; feed it from `config/lessons` and `GET /api/v1/lessons`. |
| The current content of the worker's files is added | Nothing reads the target files before dispatch. | `GAP` | `Up to 300 lines per read file`, appended by `render_mandate`; the `read:` list is the input. |

### 2.2 Isolation

| Rule | Today | Status | Smallest change |
|---|---|---|---|
| Each worker in its own git worktree on `work/<name>` | `WorktreeManager::create` creates a real worktree and a branch, but names the branch `swarm/<swarm>/<slug>` and the path `<root>/<swarm>/<slug>`. | `PARTIAL` | Branch prefix becomes `work/<name>` (name from the order), path stays under the run's root. |
| Workers never run git | True by construction in `swarm-engine`: the worker gets a prompt and a directory, the engine does every git operation. Nothing stops a worker's own shell from running git. | `PARTIAL` | Worker hooks/permissions: `disallowed_tools` already exists on the runtime request; add `Bash(git *)` to the deny list for worker launches and a test asserting it is present. |
| The orchestrator commits by explicit file name, never `git add -A` | `WorktreeManager::commit_all` runs `git add -A` and commits. | `GAP` | `commit_files(worktree, files, message)` that stages only the named files; `commit_all` stays for the verify step nobody uses it on. |
| Secret scanner runs in the same command as the push (`gitleaks ... && git push`, never in a pipe) | Documented in `CONTRIBUTING.md` and the house rules. No code performs a push. | `GAP` | The push step of the dispatch record (D3) is one command string built as `gitleaks detect ... && git push`; a test asserts the string contains `&&` and no `\|`. |
| A pull request merges only with CI green | Nothing in the product opens or merges a pull request. | `GAP` | D5 records the check result as evidence (`EvidenceRecord.commands` / `exit_codes` / `passed`) before a task can move to `done`. Opening the PR stays a documented step. |

### 2.3 Supervision

| Rule | Today | Status | Smallest change |
|---|---|---|---|
| Retries | `SwarmConfig.max_retries`, `run_task` loops and re-runs the same worker. | `EXISTS` | None. |
| Fallback chain: next model after N seconds of silence | `runner::wait_for` polls `observe` until the session leaves `Running`; it never looks at when output last arrived, and there is no chain. | `GAP` | `AgentLaunch` gains `fallbacks: Vec<ModelStep>`; `wait_for` returns `silent_for` measured from the last `TerminalOutputChunk`; after `silence_secs` the engine terminates and relaunches with the next model. |
| Hard total time cap | `ExecutionPolicy.timeout_secs` caps one process; nothing caps a task across retries and models. | `PARTIAL` | `PlannedTask.total_timeout_secs`; `run_task` stops retrying when the deadline has passed. |
| Report file `<NAME>-report.md` (what was created, what is weak) | `TaskReport` is structured and returned in `SwarmReport`; no file is written. | `PARTIAL` | Write the report markdown next to the worktree (or in `board_dir`) after each task and store its path in `TaskReport`. |
| Fencing: a stale worker's late result is discarded | Nothing. A terminated session's last output and exit code are read and used. | `GAP` | Each attempt carries an `epoch`; the task result is only accepted if `epoch == current_epoch` at the moment of completion. A test with a fake worker that outlives its termination proves the discard. |
| Kill the supervisor first, then the worker, by PID | The supervisor is an in-process tokio task; `AgentRuntimeManager::terminate` kills the worker, `kill_switch_all` exists. There is no separate supervisor process to kill. | `PARTIAL` | Keep the in-process design: cancel the task's token, then terminate its session. Document that "supervisor first" means cancel token first. |

### 2.4 Cold review

| Rule | Today | Status | Smallest change |
|---|---|---|---|
| A read-only reviewer answers `OK` / `FAIL <file>:<line> <why>` | No reviewer invocation exists. | `GAP` | A task of `kind: review` launched with read-only tools, its output parsed for `OK` or `FAIL`; the result becomes evidence (D5). |
| Compare `git diff --name-only` with the worker's perimeter, then read the whole diff | The perimeter check exists: `changed_since` + `path_is_owned`, and the worktree is reset when a file falls outside it. The diff is not shown to a reviewer. | `PARTIAL` | Include the diff (capped, e.g. 800 lines) in the reviewer prompt; store `changed_files` with the review. |
| A worker's "I compiled it" is not evidence | Nothing reads a worker's claim; `TaskReport::succeeded` depends on status and exit code, and the verify command must exit 0. | `EXISTS` | None. |

### 2.5 Cost discipline

| Rule | Today | Status | Smallest change |
|---|---|---|---|
| A live cost meter turns token usage into money with a real price list | No token accounting in the control plane; `agent-runtime` reports output and exit code, not usage. The Claude Code CLI reports `total_cost_usd` in its stream (used by `desktop/`, not by the Rust side). | `GAP` | `config/prices.yaml` (provider, model, input/output per million); `TaskReport` gains `input_tokens`, `output_tokens`, `cost_usd`; a `run_cost` aggregate. Where a CLI reports its own cost, use that number instead of the table. |
| Warnings at thresholds, hard stop for paid workers at the floor | Nothing. | `GAP` | `SwarmConfig.cost_warn_usd` and `cost_floor_usd`; the engine emits an event at the threshold and refuses to start a new paid task below the floor. |
| Mechanical work to free/cheap models | `PlannedTask` has no model field; `AgentLaunch.model` is one model for the whole engine. | `GAP` | Per-task `model` in the order (2.1 already carries it) and a per-task `AgentLaunch` derived from it. |

### 2.6 Shared memory

| Rule | Today | Status | Smallest change |
|---|---|---|---|
| One short rules-and-lessons file every agent loads at start | `config/lessons/checks.yaml` is machine checks, not prompt text; the vertical prompts are per-role; `brain` lessons are per organization. No single short file is loaded by every worker. | `PARTIAL` | `config/lessons/RULES.md` (the short file), rendered into every mandate by `render_mandate`; a test asserts the mandate contains it. |
| Whoever makes or sees a mistake adds one line with the date | A process convention (`AGENTS.md`, house rules). Not enforced. | `PARTIAL` | Reviewer step (2.4) appends a lesson via `POST /api/v1/lessons` when it fails a task, with the date in the title. |
| Decisions and handoffs live in the project repo, never `/tmp` | A documented convention; `docs/` holds handoffs. | `EXISTS` | Documented only; no code check, and that is acceptable. |
| What the owner approved is written once and never asked again | `brain` decisions API and `docs/decisions/NNNN-*`. | `EXISTS` | None. |

### 2.7 What goes to the human owner

| Rule | Today | Status | Smallest change |
|---|---|---|---|
| Only money, signatures, legal, customers, personal data, 2FA reach the owner; everything else the orchestrator decides with a recommendation | `WorkflowExecution.approval_required` and `approved_by` exist; nothing distinguishes the reason, and no screen lists them. | `PARTIAL` | `approval_kind` on the workflow payload with the closed list; the web approvals panel shows only those kinds. Anything else is a decision recorded in `brain` with the orchestrator's recommendation. |
| No question rounds | A process convention. | `EXISTS` | None. |

## 3. Sequence

```mermaid
sequenceDiagram
    autonumber
    actor Owner
    participant Web as web/ owner console
    participant API as control-plane /api/v1
    participant Orch as orchestrator module
    participant Engine as swarm-engine
    participant WT as git worktree (work/<name>)
    participant Worker as agent-runtime worker
    participant Review as read-only reviewer
    participant CI as CI (checks)

    Owner->>Web: "build X"
    Web->>API: POST /runs {goal}
    API-->>Web: run {queued}
    Web->>API: POST /runs/{id}/orchestrate
    API->>Orch: orchestrate_run(run)
    Orch->>Orch: plan orders (2.1 shape)
    Orch->>API: POST /runs/{id}/orders/validate
    alt order invalid
        API-->>Orch: verdict per order (valid, violations)
        Orch->>API: append decision (what to change)
    else order valid
        Orch->>Engine: dispatch(orders)
        Engine->>WT: create branch work/<name>
        Engine->>Worker: spawn with mandate (rules + read files)
        Worker-->>Engine: output, exit code, changed files
        Engine->>Engine: perimeter check (diff --name-only)
        Engine->>Engine: verify command, must exit 0
        Engine-->>Orch: TaskReport {outcome, changed_files, cost}
        Orch->>Review: diff + CHECK list, read-only
        alt reviewer FAIL
            Review-->>Orch: FAIL file:line why
            Orch->>Engine: retry with feedback (or reassign)
        else reviewer OK
            Review-->>Orch: OK
            Orch->>API: POST /tasks/{id}/evidence {commands, exit_codes, passed}
            Orch->>CI: push work/<name>, open PR
            CI-->>Orch: green
            Orch->>API: PATCH /tasks/{id} {status: done}
        end
    end
    API-->>Web: SSE run events (task states, costs)
```

Today the box "Engine->>Orch: dispatch" does not exist: nothing connects the control plane to
`SwarmEngine` (gap G-0).

## 4. Gaps, in the order the deliverables close them

| Gap | What is missing | Closed by |
|---|---|---|
| G-0 | The control plane never calls `kepler-swarm-engine`; `POST /runs/{id}/tasks` records tasks and nothing runs them. | D3 |
| G-1 | No order type, no parser, no validator, no endpoint. | D2 |
| G-2 | Branch name is `swarm/<id>/<slug>`, not `work/<name>`; commit is `add -A`. | D3 |
| G-3 | No silence detection, no fallback chain, no total cap, no fencing epoch. | D4 |
| G-4 | No reviewer, no `done` gate that demands an OK plus a green check. `update_task` accepts `done` from any caller. | D5 |
| G-5 | No token accounting, no price table, no thresholds, no floor. | D6 |
| G-6 | No owner console: `RunPage` shows columns of tasks, not the orchestrator chat, worker cards and approvals. | D7 |
| G-7 | No `RULES.md` loaded by every worker, no automatic lesson on a failed review. | D5 (with 2.6) |
| G-8 | `WorkflowExecution` cannot say why an approval is needed. | D7 (small schema change) |

## 5. Decisions this document records, so nobody asks twice

1. The orchestrator stays inside `kepler-control-plane` (module `orchestrator`), not a new crate.
   The dispatch goes to `kepler-swarm-engine`, which already owns worktrees, waves, perimeter and
   retries. Writing a second dispatcher would create two sources of truth.
2. The worker runtime stays `kepler-agent-runtime` with the existing adapters. No new dependency.
3. The reviewer is a worker with read-only tools and a fixed output grammar (`OK` /
   `FAIL <file>:<line> <why>`), not a new service.
4. Fencing is an epoch on the attempt, checked in process. There is no supervisor process to kill,
   so "kill the supervisor first" is implemented as "cancel the task token, then terminate the
   session".
5. CI green is recorded as evidence. Opening the pull request and merging it remain the
   orchestrator's documented steps, because the product holds no GitHub credential and this work
   adds none.
6. Prices live in `config/prices.yaml` and are data, not code. A missing price is an error for
   that model, never a silent zero.

## 6. What was not possible to verify

- "HERDR_AGENT empty" and "shared working directory" as roadmap P0 items: not present in
  `ROADMAP.md`. The working-directory problem is real for the control plane only in the sense that
  it has no dispatcher at all (G-0); `swarm-engine` already gives each task its own worktree.
- "QA ignoring worker exit codes": `swarm-engine` does check `exit_code == Some(0)`
  (`Execution::succeeded`), so the problem is again that the control plane does not use it (G-0).
- The read-only reviewer grammar has no precedent in this repository. It is specified here and
  tested in D5.
