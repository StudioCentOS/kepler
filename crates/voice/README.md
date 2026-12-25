# kepler-voice

Talk to the computer. Say the wake name or tap a key, ask, and hear the answer. Audio is recognised and spoken on
this machine and never leaves it. The text of a request goes to the agent you chose.

```
microphone → speech detector (Silero) → recogniser (Whisper) → session rules
           → direct command, or the agent (Claude Code) → gate → tools
           → sentences → voice (Kokoro) → speaker
```

| Part | File | Does |
| --- | --- | --- |
| Session | `src/session.rs` | when to listen, what is a request, what stops everything |
| Words | `src/words.rs`, `i18n/` | wake name, yes, no, stop, "open …" |
| Gate | `src/gate.rs`, `src/safe.rs` | which tool calls run, ask or are refused |
| Agent | `src/brain.rs` | one agent kept running, so an answer starts in about two seconds |
| Hands | `src/hands.rs` | screen, mouse and keyboard on Hyprland |
| Program | `src/program.rs` | a voice from another program, and when it may be used |
| Engines | `src/engines.rs` | the three models, behind the `engines` feature |

## Rules it keeps

- In the room only the name wakes it. Each phrase is recognised in memory and dropped when it does not start with the
  name. Nothing that was heard is written to disk or to the log.
- A phrase that began while the voice was speaking can wake or stop it, never be a request or a yes.
- A few whole commands run at once: time, music, volume, light, windows, Kepler, the screen, what is in `apps`, and
  yours in `safe`. So do reading a file that is not hidden, a search for names, and a new file in the work folder.
  Everything else waits for a yes: a short clear answer in the microphone, or the button. Anything else, and thirty
  seconds of silence, is a no. A yes is good once.
- The agent cannot answer its own questions: the socket refuses the programs it started, and the mouse does not click
  while a question is open.
- Secrets are refused whatever is said, and so is a tool of a server that moves money. The agent helps to prepare a
  payment on screen, each click and each text after a yes, and the owner presses the final button.

`src/safe.rs` is the list of what runs: whole forms, a program by its path and each argument it may have. A character
that means something to a shell makes the command ask, and what runs is written again from the words that were judged.
The list does not grow by programs: add your own exact command to `safe` in the settings.

- How much it asks is the owner's choice: `kepler-voice autonomy auto` (or `ask`, the default), then restart the
  service. In `auto`, searching, opening a page or an empty chat, the mouse and the keyboard run without a yes, also
  after a private reading: a hidden instruction in a page or a mail can then send that data out, or press a button
  you did not want. Clicks and keys still ask when a title on the screen speaks of paying or signing, typing asks
  in a terminal, and refusals, deletions, sending with a server's tool and all other commands stay as below. A
  payment page whose title does not say so is not noticed. The agent cannot change the choice.
- In `ask`, nothing is looked up outside without a yes. A page, a web search or a catalogue gets words of the agent, so each
  one asks, and the question says the whole address or the whole search: a longer one is refused. Once a
  conversation has read a file, a mail, the calendar or the screen, the question says that too. A yes then is what
  keeps a hidden instruction from carrying something out: listen to the words before giving it.
  A tool of a server that gets an address in any field counts as a page.
  An address without `http` in front of it is not recognised: such a tool asks, and the question may be cut at 120
  letters.
- A file that instructs an agent, such as `CLAUDE.md`, is never written: the next conversation would know what it says
  without having read it.
- A tool of a server runs without asking only when its name starts or ends with a word of reading and has none of
  doing. One that sends is refused unless the call says who gets it, and the question names everybody, copies too.
- What it says stays on this machine, unless you set `voice_program`. That program gets only sentences of
  conversations that used no tool outside `open_tools`; the local voice says the rest, and whatever it fails to say.
  It gets at most 400 letters at a time and 6,000 in ten minutes. The agent may repeat what is in its
  `instructions`, so keep private facts out of that file.

Limits. The agent can read a file that is not in `secrets`, so put there every name that must stay private. A search
of files tells in which ones a word is, hidden ones too. The program in `fallback` gets the question only; for OpenCode every
tool is turned off.

## Build and run

```bash
cargo build --release -p kepler-voice --features vulkan   # `engines` without a graphics card
install -m755 target/release/kepler-voice ~/.local/bin/
```

If the link step misses shaders, look at `glslc`: version 2026.5 fails with `-O` on the shaders built with
`-DRTE16=1`. A `glslc` earlier on the `PATH` that drops `-O` for those is enough.

It needs PipeWire (`pw-record`, `pw-play`), and `grim`, `wtype` and access to `/dev/uinput` for the hands. The models
go in `~/.local/share/kepler/voice`:

| File | From |
| --- | --- |
| `ear.bin` | a whisper.cpp model, `ggml-large-v3-turbo-q5_0.bin`: smaller ones miss the name |
| `silero.onnx` | Silero VAD, version 6 |
| `kokoro-v1.0.onnx`, `voices/<name>.f32` | Kokoro 1.0; a voice is its array of 510 × 256 floats, without a header |
| `libonnxruntime.so`, `libespeak-ng.so`, `espeak-ng-data/` | ONNX Runtime 1.32 and espeak-ng 1.52 |

`~/.config/kepler/voice.json` changes the language, the names, the voice, the apps that "open …" knows, the tool
servers and the instructions of the agent; `src/config.rs` lists every field. A file that does not parse stops the
program, so a typo cannot switch a refusal off, and `secrets` and `money` only add to the built-in ones.
`kepler-voice settings FILE` joins a file to the settings that are there: use it instead of copying one over them. Every
other setting the file names is replaced, `safe`, `open_tools`, `voice_program` and `agent.command` too. At
every start the service writes its guards in the log.

The line on the screen, the console for Omarchy and the service unit are in [`integrations/omarchy/voice`](../../integrations/omarchy/voice).
Bind a key to `kepler-voice tap`.

## Check it

`kepler-voice say "text" out.f32` and `kepler-voice try in.f32` run the voice and the recogniser on files, without a
microphone and without a sound. `kepler-voice ask "text"` sends a request to the running service.
