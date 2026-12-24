# 0042: A lesson is proved by a later review

- **Status:** Accepted
- **Date:** 2026-12-24
- **Amends:** [0018](0018-lessons-from-reviews.md), points 1 to 3

## Context

Decision 0018 let only a person turn a draft into a lesson, and asked for a regression test. Nothing wrote that
test, the API did not take one and no page showed the drafts, so every draft stayed a draft and no agent ever
learned from a review. The drafts of the first real days were not about code either: they said that the
reviewer had not answered.

The text of a lesson is still written by a model and still reaches every later agent of the project.

## Decision

- A review that broke (no answer, no diff) writes no lesson.
- A later review that passes, with the checks of its task green, proves the drafts about the files it read:
  the defect was there and a cold reader no longer finds it. The proof is written on the lesson.
- A proved draft becomes a lesson by itself, signed `kepler:proof`, unless its file or its words touch access,
  money, sending, publishing or deleting, or talk to an agent instead of naming a defect. Those keep the proof
  and wait for a person.
- A lesson learned by itself is let go when its defect comes back three times.
- A person sees them all in the Brain, keeps one with a line on how to check it, or stops one. The
  decision is signed with the id of the account, never its address, because the signature reaches the models.
  An agent cannot decide.

## Consequences

- The person is no longer the only gate in front of a text a model wrote. The list of words is coarse on
  purpose: it holds back harmless lessons rather than letting one through on what matters.
- A pass is weaker than a regression test: a second reviewer can miss what the first one saw.
- The rows written before this decision by reviews that broke stay in the table and are not shown.
