# 0045: A Brain that lives elsewhere is asked, not copied

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

Each kind of knowledge has one home: the owner's own notes, the rules and notes of those who build software, and the
Brain of a company with its customers in it ([0024](0024-owner-brain-single-vault.md), [0029](0029-doctrine-in-the-brain.md)).
Whoever searches in Kepler often needs the third one. Importing it would put data of customers in a second place,
where nobody corrects or deletes it.

## Decision

- `KEPLER_BRAIN_BESIDE` is `name=program`. The program gets the search as its last argument and prints
  `{"found": [{"title", "text", "when"}]}`.
- The Brain page shows its answer under its own results, under that name, once the search has rested.
- Kepler keeps nothing of the answer, and an answer it cannot read is not quoted in the log. No prompt and no agent gets it, and there is no button that saves it as a note.
- The guard is the one of [0044](0044-one-page-for-every-agent.md): the person who set the server up, from the page
  or the app. Like that setting, it is for the owner's own computer.

## Consequences

- The other Brain sees the words of the search.
- When it does not answer, the page says so and the notes of Kepler are there all the same.
