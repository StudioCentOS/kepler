# 0049: One board over every project

- **Status:** Accepted
- **Date:** 2026-12-24
- **Follows:** [0030](0030-many-projects-at-once.md), [0046](0046-a-defect-of-a-product-becomes-an-order.md)

## Context

The task board showed one project at a time, with six columns made for the agents. The same product could be two or
three projects, requests lived in files, in GitHub and in other products, and nothing answered the first question of
the person who opens Kepler: what waits for me, what moves, what is finished.

## Decision

- The task board opens on all the projects, in four columns: to do, in progress, waiting for you, done this week. The
  six states stay on the board of one project, which opens from its name.
- A card waits for the owner only when it is blocked by `owner`: money, contracts, releases, personal data. A card
  stopped for any other reason is in progress, because clearing it is the work of the agents. Three cards a day are
  shown, and the number of the others. A yes or a no that stops a run is always shown.
- Done needs a proof. The server refuses an agent that moves a card to done with nothing that was checked. The word of
  a person is a proof and is written down as theirs. A card called done before this rule, with nothing behind it,
  shows as "No proof yet".
- Work that lives elsewhere is one card with its address (`sourceProvider`, `sourceRef`, `sourceUrl`). Bringing it in
  again updates it. What lives in er0s is read-only here: it is changed there.
- A project can be private. It is there for its owner in person, and for no agent: not in the lists, not in its cards
  or notes, not in what the leads know. Only its owner, never an agent, sets it.

## Consequences

- One rule, `visible_projects`, decides who sees a project. The copies of that rule now call it.
- A script that brings work in as the owner must send `addEvidence` with what is done, or the card says that the owner
  accepted it.
- An agent that gets a 409 for a missing proof has to run the check, not to write a sentence.
