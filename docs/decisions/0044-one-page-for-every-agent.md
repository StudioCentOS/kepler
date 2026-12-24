# 0044: One page for every agent

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

Whoever runs many coding agents keeps them in terminals, on more than one machine, and has to open each one to
learn who is working, who asks something and who is done. Kepler showed its own agents, and looked for terminals in
a program that was no longer the one that kept them, so it said that there were none.

## Decision

- Agents is one page: what needs you, what is at work, what is queued, finished or at rest. The agents of Kepler
  and the ones in terminals are in the same list.
- `KEPLER_TERMINALS` names the program that keeps the terminals (`hc`). Kepler asks it for the list and for one
  screen at a time, only while the page is in view, and stores nothing.
- Only the person who set the server up sees them, from the page or the app: not an agent, not a program that
  carries the token of their session, not another member. For everybody else there are none.
- The page reads. Writing to a terminal is a setting of its own, `KEPLER_TERMINALS_WRITE=on`, because words there run
  on the machine. The same person writes, from the page. Who wrote, where to, how many letters and their
  SHA-256 are in the audit log before it is typed. The words are not: whoever administers the organization reads and
  exports the log, and it is never erased. Who has the words can prove that they are the ones. Nothing is typed into a terminal that asks something, so a message is never the yes to a
  permission; `hc` checks it again (`--if` with the state just read), and Kepler never tells it to force. When `hc` does not
  answer in 8 seconds Kepler ends it, and the page says that the message may have arrived. The voice and the tools of
  agents have no such route.
- Without the setting nothing changes. It is for the owner's own computer: never set it on a server, on a node of a
  customer or on a Kepler that is reached from outside, because the program joins other machines and shows their
  screens too.

## Consequences

- A terminal on another machine shows as far as that machine answers.
- A screen may show anything its program printed, private things too. It goes to the browser of its owner and
  nowhere else.
