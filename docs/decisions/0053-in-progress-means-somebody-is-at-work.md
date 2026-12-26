# 0053: In progress means that somebody is at work

- **Status:** Proposed, until its tests and the page are seen working
- **Date:** 2026-12-26
- **Amends:** [0049](0049-one-board-over-every-project.md), the column of a card that stopped

## Context

A card said "in progress" for as long as nobody touched it. A server that restarted, or an agent that closed its
terminal, left it there for ever, and the owner was told a number of works in progress that was false. Decision 0049
made it worse: a card that stopped was counted in progress, because clearing it is the work of the agents.

## Decision

- An order that lost its server stops, and its card says so and in which folder the work is. Kepler looks every
  minute, not only when it starts.
- An agent started in a terminal from a project gets a card. It stops when the terminal is gone, or when the agent
  ended its turn more than fifteen minutes ago. If it goes back to work, so does the card.
- A machine that does not answer proves nothing: its cards stay as they are. So does the card of an agent that asks
  something.
- On the board over every project a card that stopped is in "to do", with the word Stopped. "Waiting for you" is
  still only for what the owner must decide.
- The card has the name of the terminal and never the words it was given, nor its folder: more people read the board
  than the terminals.

## Consequences

- Kepler does not say that the files of a terminal are saved, because it does not look. It says where they are.
- An agent started outside Kepler has no card, and a card moved to "in progress" by hand has no agent to look at.
  Both still say whatever they said.
