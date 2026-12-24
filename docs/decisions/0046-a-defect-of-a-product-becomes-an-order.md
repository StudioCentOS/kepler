# 0046: A defect found by a product becomes an order in Kepler

- **Status:** Proposed
- **Date:** 2026-12-24
- **Relates to:** [0042](0042-a-lesson-is-proved-by-a-review.md)

## Context

er0s already recognises a fault of its own code and writes one task per fault. Until today a person
copied that task into Kepler, or an agent with a terminal on the server took it. The task waited for
the copy, not for the repair.

## Decision

1. **Kepler asks, the product answers.** A project can have one *defect source*: an address and the
   name of the variable that holds its key. The product never calls Kepler, which may run on a
   computer nobody can reach.
2. **One defect, one row.** The identifier given by the product is unique for the project. Reading
   the same list twice, or restarting in the middle, starts nothing twice.
3. **Only what the product wrote itself starts work.** A defect starts alone when its kind is on a
   closed list: a service that is down, an automation that failed, a quality check that is red.
   Everything else is listed and waits for a person. A mark such as `untrusted_input` is not enough,
   because whoever forgets to set it looks clean.
4. **Facts in fields, never free text.** The product sends the kind, the name of the service or the
   identifier of the automation, an error code from a closed list, the version, how many times and
   since when. A field that does not fit its form makes the defect wait for a person. The text of an
   error, which may come from outside, is not sent, and the key is not widened to read it.
5. **One worker at a time.** `taken` takes the defect away from every other worker of the product in
   one step and lasts one hour. Kepler renews it while it works. When Kepler stops, the hour passes
   and the defect goes back to a person.
6. **The usual path, with its usual checks.** The defect becomes a plan, the plan becomes orders, a
   worker writes in its own copy, the proof must fail without the change, a second model reviews. The
   daily limit of launches applies.
7. **Some changes always wait for a person:** the gate, the queue, permissions, approvals, money,
   migrations and keys, whatever the origin of the defect.
8. **The worker never pushes to the working branch of the product.** Its commit goes to
   `refs/salvataggio/kepler-<id>` and enters the branch by the road the product already has. Kepler
   sends `repaired` only when the commit is on the working branch.
9. **Repaired is not released, and does not close the defect.** The product keeps it as *repaired in
   the code, waiting for the release*. The product itself closes it, when it runs a version that
   contains the commit and the fault has been gone for a day. If the fault returns, it opens again.
10. **A failure is said.** A refused plan, a failed run or a question sends `released_back` with a
    reason from a closed list, and the reason goes to the inbox with the words of the Orchestrator, which
    the product never gets. An answer that cannot run is asked once more. `not_in_code` is sent only when
    the answer says so: no order is not an answer about the code. Kepler does not try that defect again
    until a person says so. When the product is down, Kepler sends the message again later and does not
    repeat the work.
11. **Off until switched on**, per project, by whoever may manage its integrations.

## What the product has to offer

| Call | Body | Answer |
|---|---|---|
| `GET {address}/defects` | | `{id, kind, subject, error_code, version, times, since}` for each open defect of the product |
| `POST {address}/defects/{id}/taken` | | until when; 409 when somebody else has it; again to renew |
| `POST {address}/defects/{id}/released_back` | `{reason}` | `not_in_code`, `plan_refused`, `run_failed`, `needs_person` or `stopped` |
| `POST {address}/defects/{id}/repaired` | `{commit, summary}` | the state that waits for the release |

`kind` is `service_down`, `automation_failed` or `quality_check`. `error_code` is `timeout`, `unavailable`,
`refused`, `exit_code`, `out_of_memory`, `bad_answer`, `check_failed` or `unknown`. `subject` and `version`
have no spaces, `times` is a number, `since` is a date in RFC 3339. A defect that waits for a release is no
longer on the list. A commit that enters the branch rewritten, by a squash for example, is another commit:
the repair must be merged as it is.

Every call can be sent twice with the effect of one. The product does not trust the word of Kepler:
`commit` has 40 digits and must be on the working branch, `summary` is cut and read as the text of
somebody else.

## The key

- It opens these four calls. Every other route answers 403: reads, the Brain and the MCP tools
  included. The test walks all the routes of the product, not a list written by hand.
- It is a kind of its own, chosen when the key is made and never changed. A person makes it, it
  expires, each use is in the audit log, and it cannot be made on the server of a customer.
- Kepler stores the name of the variable, never the value, and the value is never in the environment
  of a worker. The address is fixed and `https`, no redirect is followed, the answer has a size
  limit, and an identifier is accepted only as a UUID.

## How it is proved

A made-up product with one real defect in a small repository: the defect is read, repaired and
reported without a hand on it, and the product closes it after the release. Each of these must also
hold, and its test must fail without the rule:

- a defect of a kind outside the list does not start;
- repaired and not released, with the fault still there: it does not start again;
- Kepler switched off halfway: after an hour the defect is with a person;
- Kepler and an agent of the product at the same moment: only one takes it;
- an invented commit is refused;
- the key on every other route: 403;
- the list read twice, and a product that is down.

Until a made-up fault reaches its closing, the agent with a terminal in er0s stays on.
