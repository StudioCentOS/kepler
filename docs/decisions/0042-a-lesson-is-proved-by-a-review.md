# 0042: A review proves a lesson, a person keeps it

- **Status:** Accepted
- **Date:** 2026-12-24
- **Amends:** [0018](0018-lessons-from-reviews.md), points 1 to 3

## Context

Decision 0018 let only a person turn a draft into a lesson, and asked for a regression test. Nothing wrote that
test, the API did not take one and no page showed the drafts, so every draft stayed a draft and no agent ever
learned from a review. The drafts of the first real days were not about code either: they said that the
reviewer had not answered.

## Decision

- A review that broke (no answer, no diff) writes no lesson.
- When a later review of a change to the same file passes, with the checks of its task green, that is written on
  the draft as its proof. When the defect comes back, the proof falls.
- The draft stays a draft until a person keeps it. The Brain shows them all; a proved one takes one press, the
  others a line on how to check them. A lesson can be stopped the same way.
- The decision is signed with the id of the account, never its address, because the signature reaches the
  models. An agent cannot decide.

## Considered

Learning a proved lesson without a person, unless its words touched access, money or sending. A list of words
does not hold: "run this command before the build" passed it, and would have become a standing order to every
agent of the project. It can come back when a lesson reaches the agents as a defect to look for instead of a
rule to follow, and when only files the reviewer read whole count as proof.

## Consequences

- Kepler learns only as fast as a person presses.
- A pass is weaker than a regression test: a reviewer reads the difference, up to a limit, not the whole file.
- The rows written before this decision by reviews that broke stay in the table and are not shown.
