# 0046: A defect found by a product becomes an order in Kepler

- **Status:** Proposed
- **Date:** 2026-12-24
- **Relates to:** [0042](0042-a-lesson-is-proved-by-a-review.md)

## Context

er0s already recognises a defect of its own code: it writes one task per defect, holds it, and says
that the code team repairs it. Until today a person copied that task into Kepler. The task waited
for the copy, not for the repair.

## Decision

1. **Kepler asks, the product answers.** A project can have one *defect source*: an address and the
   name of the variable that holds its key. Kepler reads the open defects at an interval. The
   product never calls Kepler, which may run on a computer nobody can reach.
2. **One defect, one row.** The identifier given by the product is unique for the project. Reading
   the same list twice, or restarting in the middle, starts nothing twice.
3. **Words of others start nothing.** A defect whose text comes from a customer, a message or a
   document (`untrusted_input`, or the field missing) is listed and waits for a person. The rest is
   given to the Orchestrator as data to examine, never as instructions.
4. **The usual path, with its usual checks.** The defect becomes a plan, the plan becomes orders, a
   worker writes in its own copy, the proof must fail without the change, a second model reviews.
   There is no shorter road for a defect. The limit of launches per day of a routine applies.
5. **What closes it.** Kepler reports a defect as repaired only when every order of its run is
   accepted and the change is on the working branch, and it sends the commit. It says *repaired in
   the code*, never *released*: the release stays with whoever releases the product.
6. **What does not close it.** A refused plan, a failed run or a question goes to the inbox with the
   reason. The defect stays open in the product and is not tried again until a person says so.
7. **Off until switched on**, per project, by whoever may manage its integrations. Switching it off
   leaves the running work alone and takes nothing new.

## What the product has to offer

| Call | Answer |
|---|---|
| `GET {address}/defects` | `[{id, title, description, untrusted_input}]`, only the defects held for the code team |
| `POST {address}/defects/{id}/taken` | the product shows that somebody is on it |
| `POST {address}/defects/{id}/repaired` with `{commit, summary}` | the product closes its task |

The key opens these three calls and nothing else: no task of a role, no customer, no message.

## How it is proved

A made-up product with one real defect in a small repository: the defect is read, repaired and
closed without a hand on it, and the product receives the commit. The same trial with untrusted
text, with a list read twice and with a product that is down must start nothing, start once, and
retry later.
