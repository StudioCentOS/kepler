# 0041: The library is the files of the machine

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

Whoever runs coding agents keeps skills (`SKILL.md`) and prompts as files, and every tool of the machine reads
them from one folder. Kepler had its own list of skills in the database: a skill written in one place was
missing in the other, and a copy went stale the day after.

## Decision

- The files are the only copy. `KEPLER_LIBRARY_DIR` names the folder: `skills/NAME/SKILL.md` and
  `prompts/**/NAME.md` (`KEPLER_PROMPTS_DIR` when the prompts are elsewhere). Kepler lists, reads, writes and
  deletes them there, and keeps nothing of them in the database.
- Without the setting there is no library. With it, only an owner of the first organization of the server
  opens it, and an agent never does: the folder is of who runs the machine, not of who signs up on it.
- A save names the text it replaces, so it never covers a change made by another tool. A deleted file moves
  whole to `.trash` beside the library.
- A skill in the library counts as reviewed: its owner put it there. A skill taken in by hand in Kepler, or
  paused there, stands before it; the registry comes last.
- A message that starts with `/name` is answered following that skill, also one only a person may start.
  Whoever writes the orders sees at most 40 names, the closest to the request.
- A model can write the first version. Nothing is saved before a person has read it.
- A skill can be tried on three requests, answered with it and without it. The judge does not know which answer
  had the skill, and no tool runs.

## Consequences

- A skill changed in an editor works in the chat at the next message, without an import.
- On a shared server the setting stays off, and the registry and the Market work as before.
