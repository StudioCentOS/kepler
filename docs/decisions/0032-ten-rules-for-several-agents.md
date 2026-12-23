# 0032: Ten rules for several agents

- **Status:** Accepted
- **Date:** 2026-12-23

## Context

Several agents on one request do worse than one when the parts depend on each other: messages are vague,
promises are not kept, and errors pass from one to the next. [CooperBench](https://arxiv.org/abs/2601.13295)
measured 30% less success for two agents than for one, and
[Scaling Agent Systems](https://arxiv.org/abs/2512.08296) between 81% more on work that divides and 70% less
on work that does not. The owner of Kepler wrote ten rules from these studies and from his own days with
many agents.

## Decision

Kepler holds each rule in code where it can, and in the instructions of the Orchestrator and of the leads
where only judgement can.

| # | Rule | Where Kepler holds it |
|---|------|-----------------------|
| 1 | One agent is the normal case. A second starts when its part is understood, written and checked alone | Instructions |
| 2 | Divide by piece of the product, not by trade: who writes a function writes its test | Instructions; a change without a test is marked as not proven |
| 3 | A file has one owner | A plan with overlapping files is refused; a worker that writes elsewhere is rejected |
| 4 | Finish before starting | Instructions; what waits is on the board |
| 5 | One integrator | Only Kepler merges accepted work into the working branch and pushes it |
| 6 | Deliver a commit, not a story | The work of an order is its commit; its check runs before the review |
| 7 | Agents tell each other facts only | A worker gets its order and nothing of the others; a lead gets the outcome of its orders with the reason |
| 8 | The machine is a resource with a line | `KEPLER_MAX_AGENTS`; one check at a time on the build machine |
| 9 | The proof looks like real life, and somebody else reads it | The project's own check in a copy of the project; the reviewer is never the model that wrote |
| 10 | A rule that matters becomes a check | This table; a wrong guard is fixed with a case that must pass and one that must stop |

## Consequences

- A plan of one order is not a poor plan. The Orchestrator is told so.
- Rules 1, 2 and 4 depend on the model that plans. If the record of the runs shows that it ignores one of
  them, that rule needs a check in code.
