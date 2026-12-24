# 0043: The owner's rules stay in their files

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

Whoever runs coding agents has written how they want work done, in a file every agent of the machine reads, and
keeps a record of what they decided. The Orchestrator saw neither: it asked what was already answered, and
worked by other rules than the agents beside it. A copy in the Brain would be old the day after.

## Decision

- `KEPLER_OWNER_RULES` lists the files. They are read at every message and nothing of them is kept, except the
  number of characters that went into the answer.
- `KEPLER_OWNER_DECISIONS` names a program. It gets the request as its last argument, has four seconds and sees
  none of the server's environment. What it prints goes into the answer as things already decided.
- Only the owner of the organization that set the server up gets them, writing in person: never a member, an
  agent, or a worker. Only Claude receives them, since the other models may answer from a service that the rules
  were not written for.
- Without the settings nothing changes.

## Consequences

- A rule changed in an editor holds at the next message.
- An answer carries up to 48,000 characters more. They come early and rarely change, so the provider's cache
  keeps most of their cost away; the decisions come last.
