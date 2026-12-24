# 0039: One voice for the computer, in Rust, that asks before what cannot be undone

- **Status:** Accepted
- **Date:** 2026-12-24

## Decision

1. **One program, `crates/voice`**, listens, understands, acts and answers. It replaces every separate voice helper of
   the desktop. It lives here because it drives software and the computer; a business product reaches it as a tool
   server in the settings, and may use the same crate.
2. **Sound stays on the machine.** The three models run locally. Only the text of a request goes to the agent.
3. **One agent is kept running** and acts through tools. Fixed commands ("open …", workspaces, typing) need no model.
4. **Every tool call is judged here, not by the agent**: it runs, asks, or is refused. A yes comes from the
   microphone or the button, is short and clear, and is good once. Text that the agent read is never a yes.
5. **Its own voice is never obeyed.** A phrase that began while it spoke can only wake or stop it.
6. **The rules are pure code with tests; the models are an optional feature**, so the workspace builds and tests
   without native libraries.
7. **When the agent is not available a free model answers and says that it cannot act.**

## Consequences

- The recogniser stays in the memory of the graphics card and reads every phrase in the room, a short burst each time.
  A small model that only looked for the name was tried first: it missed five calls out of thirty-three. The voice
  loads at the first answer and leaves after five idle minutes.
- The gate has a list of what is safe, and everything else asks. The first version listed what is dangerous, and a file
  written and then run, or a click on Send, passed it. More questions is the price.
- Echo is avoided by rule, not by cancelling it: to interrupt, say the name or "stop".
