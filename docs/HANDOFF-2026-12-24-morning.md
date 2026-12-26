# Handoff, 2026-12-24 morning

It follows [the one of the night](HANDOFF-2026-12-24-night.md). Its eleven defects of the Market are closed.

## State

| Item | State | Proof |
|---|---|---|
| Owner's local Kepler | trial build of `b969b1c`, marked as not 0.8.0 | hash of the running program is the one CI built, 114 tables, no row lost |
| Owner's rules and past decisions | on, for the owner and Claude only ([0043](decisions/0043-the-owner-s-rules-stay-in-their-files.md)) | on the running server: an answer quoted a decision, the same conversation with another model was refused |
| Voice | `85a3e42` installed | hash of the running program; on the installed service a mail was read, then a page and a search were refused |
| Page Agents, reading | written, off ([0044](decisions/0044-one-page-for-every-agent.md)) | guard tried against PostgreSQL; eleven window sizes |
| Brain beside | written, off ([0045](decisions/0045-a-brain-beside-is-asked.md)) | same guard; tried with a made-up Brain at 1440 and 390 px |
| Writing to a terminal | written in a separate copy, not compiled, not pushed | none yet |
| 0.7.1 and 0.8.0 | not released, they wait for the owner | |

## Before the two pages go on

1. The counter-proof: on `1a148c4` or later, without the call to `hosts()` in `for_the_owner`, `tests/terminals.rs`
   must fall on a line that expects `nothing`, not on a compile error. The same test must have been seen green on the
   same commit. It waits for a turn on the build server.
2. They are switched on one at a time, only on the owner's own computer, never on a server.
3. Install `95b0c1b` or later for the Brain beside: before it the date of a note is broken into letters.

Writing to a terminal goes to the security review before it is switched on, even for a trial.

## Known limits

- The voice has not been tried with a real microphone since the update.
- When the graphics card is full the voice falls once, then starts on the processor. No automatic test covers it.
- Answers of the API are not compressed. That needs a new dependency, so the owner decides.
- The rules were tried through the API with the owner's session, not with a click on the page.

## Still open

- One real job on another product, from order to commit, inside Kepler on the build server.
- A real working day on three projects. No date for the move can be given before that day passes.

## Learned

- To install a build its commit message needs `[keep-api]`, or CI does not keep the program.
- A trial instance gets made-up programs, never the real terminals or the real Brain.
- An idle agent ends by itself. To see whether one is left behind, end the voice while it works.
