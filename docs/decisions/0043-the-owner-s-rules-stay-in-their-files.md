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
- Only the person who set the server up gets them. The server writes down who that is the first time an owner
  appears (`server_owner`), and nobody takes their place when they leave.
- They write in person, from the page or the app. An agent, a worker, or a program that carries the token of
  their session does not count.
- Nobody else may read the answer: the organization has one member and no open invitation. An agent whose
  instructions a member wrote could otherwise repeat the rules to that member.
- Only Claude receives them, since the other models may answer from a service that the rules were not written
  for. A conversation that had them goes on with Claude only, and what its lead said last is left out of what
  the Orchestrator tells another model.
- Without the settings nothing changes.

## Consequences

- A rule changed in an editor holds at the next message.
- An answer carries up to 48,000 characters more. They come early and rarely change, so the provider's cache
  keeps most of their cost away; the decisions come last.
- An answer may repeat a rule. Somebody who joins the organization later reads the conversations that are
  already there, and an order that Claude wrote carries its words to the worker that takes it, on any model.
- A program that has the owner's session and pretends to be the page is not told apart. On the same machine and
  account it could read the files themselves.
