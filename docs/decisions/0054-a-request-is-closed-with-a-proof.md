# 0054: A request is closed with a proof

- **Status:** Proposed, until its tests and the page are seen working
- **Date:** 2026-12-26
- **Follows:** [0049](0049-one-board-over-every-project.md)

## Context

The owner's requests lived in a file on one computer. An agent on another machine could not write to it, and a row was
called done because a change was merged. The board of Kepler already held the work of the same products.

## Decision

- A request is a card of the board with a row beside it (`card_requests`): its first words, its follower, its proof.
  The Roadmap page and the board show the same data. A theme is a goal of the project.
- An agent closes a row only with what it saw, where and on which machine. The server refuses anything else, on the
  Roadmap and on the board. It also refuses words that say only that something was merged, tested or sent. It cannot
  tell a false sentence from a true one: the owner reads the proof.
- Only the owner ticks a box, takes the tick back or drops a request. A double is closed into the row that holds the
  work. An agent never deletes a request.
- One agent follows a row, and an agent follows three at most. A row whose agent was not heard for eight minutes says
  that it stopped, and another agent can take it.
- The agents of a machine sign in with a token of that machine, which opens the Roadmap and nothing else. The machine
  in a follower's name comes from the token. The name of the agent is what the agent says.
- A personal request leaves a neutral title on its card. Its title, theme and words are only beside it, where only its
  owner in person reads them. Others get a number.
- The words a request was asked with are read only by the person who asked. Others and agents read its title.
- The register comes in through an import that the owner calls. What Kepler already holds is never written over.

## Consequences

- An agent that works for a long time without calling the Roadmap has to say that it is alive, or its machine does
  (`POST /api/v1/roadmap/alive`). Kepler does not ask any other program who is at work.
- An agent that signs in with the session of a person is that person for Kepler. Agents need the token of their machine.
- A board card with a goal is on the Roadmap too. It becomes a request the first time somebody acts on it there.
