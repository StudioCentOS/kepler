# 0051: A history of the agents, kept by their owner

- **Status:** Accepted
- **Date:** 2026-12-25
- **Follows:** [0044](0044-one-page-for-every-agent.md)

## Context

The Agents page shows what is on the screens now and stores nothing. Whoever runs many agents also has to judge them:
what each was asked, whom it wrote to, who never got an answer, what it finished and with which proof. That needs the
past, and the past is already on the disk: every coding agent writes a transcript of its own.

## Decision

- `kepler history collect <folder>` reads the transcripts of Claude Code and OpenCode and keeps the events: messages
  between agents, words of a person, turns, commits and errors of tools. After the first time it reads only what is new.
- Other machines are read over `ssh` by the same program there. A transcript never leaves its machine: the events do.
- **The rule of 0044 on screens stays.** Kepler still keeps nothing of a screen. The history is a second thing, off
  until its owner names a folder and writes the settings in it.
- **It is files of the owner, not tables.** The folder opens for its owner alone (0700, files 0600), and the program
  refuses one that is open to others. In the database, the words would be in its backups, in the export of an account
  and in reach of who administers it.
- **Words are kept only where the owner said so.** Without a named folder there are numbers alone. A session that was
  ever in another folder gives numbers alone, and so does a message when one of its two ends is such a session. Words
  kept before that was known are taken out.
- **Words pass through the secret filter of the Brain before they are written**, on the machine they are read on.
  The filter is now a crate of its own, so there is one.
- **A message counts once.** A transcript repeats it in the queue and in copies of requests: only the record that gave
  it to the agent counts, and the command that sent it is matched to its arrival.
- **What is not known is said.** An unknown sender stays unknown, and the first words of a session are of an unknown
  author, because whoever started it may have passed them. A machine that did not answer is not measured, never zero.

- **The page is read by who may see the terminals,** with the same guard as 0044: the owner of the server, from the page
  or the app. A program with their token, an agent and another member get nothing.
- **One scorecard, the same for every agent, the orchestrator too:** orders received, requests closed with a proof,
  opened again, the middle time to the proof, messages without an answer, errors of tools, votes. Every number opens
  the events it is made of. No model gives a vote or fills a gap: what was not measured says so and is not a zero.
- **Requests and votes are read from the files the owner already keeps.** The settings say where they are, which states
  mean closed and which field names the agent. Closed takes the state and a written proof. A vote that names no agent
  is given to nobody.

## Consequences

- A message sent by a script that the agent ran, and not by the command itself, is seen only where it arrives.
- The filter knows the shape of keys and of personal data. It does not know a name of a customer: that is what the
  closed folders and the private words of the settings are for.
- OpenCode is read with the `sqlite3` program. Without it, its sessions are not measured.
- Deleting the folder deletes the history. The transcripts stay as they are.
