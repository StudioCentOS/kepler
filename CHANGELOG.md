# Changelog

Notable changes, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/). Move the `Unreleased` entries under a new
heading when you cut a release (see [docs/releasing.md](docs/releasing.md)).

## Unreleased

### Before you update

- Projects are for the people in them, everywhere: the owner of the project, its members, and the owners and admins of the organization. A member who used to see a project without being in it no longer does; an owner or an admin adds them under People on the page of the project.

### Added

- Browser: on your own computer agents can use the er0s browser, signed in with the account you pick. The sites, the three levels and your yes in the Inbox stay. Set `KEPLER_ACCOUNT_BROWSER` to its program ([decision 0052](docs/decisions/0052-one-browser-with-er0s.md)).
- Task board: an order that lost its server no longer reads "in progress". Its card says that it stopped and in which folder its work is. Kepler looks every minute, not only when it starts.
- Task board: an agent started in a terminal from a project has a card, which stops when the terminal is gone or still for fifteen minutes, and goes on when the agent does. What stopped is in "to do" and no longer counts as in progress ([decision 0052](docs/decisions/0052-in-progress-means-somebody-is-at-work.md)).
- New project: the window asks where the project lives, this computer or a server, so its agents start there at once. A folder chosen here becomes its home too.
- Agents: what an agent asks in its terminal is answered from the Agents page, with the lines of its question as buttons. The server chooses only while the question is still the one that was read, and boxes to tick stay in the terminal.
- Projects: a project says where it lives, a folder on this computer or on a server the terminals are joined to. From the Agents page its owner starts an agent there, in a terminal that goes on when the app and the computer are off, and every session in that folder is listed under the name of the project. `KEPLER_TERMINALS_AGENT` names the program that starts, `claude` when it is not set. Nobody else sees or starts any of it (#415).
- The interface speaks Italian. Kepler follows the language of the computer; Settings, Appearance, Language changes it. What people and agents write stays in their own words. `node desktop/scripts/i18nMessages.mjs` lists what a translation lacks, and a test stops a text without one.
- Cloud: write what is left of a Google Cloud credit and what to keep. Kepler counts what its machines cost, starts only what still fits, and stops everything with a warning when the part to keep is reached.
- Task board: it opens on every project at once, in four columns: to do, in progress, waiting for you, done this week. Three decisions a day, the rest waits. The name of a project opens its own board, with its notes beside it ([decision 0049](docs/decisions/0049-one-board-over-every-project.md)).
- A project can be private: only its owner sees it, and no agent does.
- Cards: work of another product keeps its address and is one card however often it is brought in, and an agent moves a card to done only with a proof.
- New project: Kepler chooses the team, or you do. Say what you want and Kepler looks at the folder, picks the
  agents, gives each one the skills and plugins of its work, names a reviewer and says why. Or make every agent
  yourself, with your own instructions, model, skills and plugins, also starting from Kepler's choice. In chat, a
  project asked for without naming agents gets its team the same way.
- Sign in: no more note about sign-in providers that are not set up; it told a person nothing they could use.
- Chat: the Orchestrator knows that a chat opened in a project is about that project, and no longer asks which one.
- `kepler do <project> <message>` hands work to the chat of a project, where Claude Code does it in its own copy. The voice uses it. The conversation is in the list of the project, and the desktop app opens on it (`#chat=<id>`).
- Models: the menu says which version of Opus, Sonnet and Haiku answers, once one has answered.
- A project can take the defects its product finds in itself: Kepler reads them, repairs what is in the code on the usual path and tells the product which commit repairs them. The repair is pushed beside the working branch, never on it, and the product closes the defect after its own release. Off until the owner of the server switches it on ([decision 0046](docs/decisions/0046-a-defect-of-a-product-becomes-an-order.md)).
- Agents: the owner of the server can write to an agent in a terminal, with `KEPLER_TERMINALS_WRITE=on`. The audit log says who, where and when, with the digest of the message and never its words. It never goes to one that asks something.
- Brain: a search can ask a second Brain that lives elsewhere, a company's for example, and shows its answer under the notes. `KEPLER_BRAIN_BESIDE` names it. Nothing of it is copied.
- Agents: one page for who is working, who waits for you and what is finished. With `KEPLER_TERMINALS` it lists the coding agents in your terminals too, on every machine, and shows their screens as they move. It only reads.
- Plans: every plan the Orchestrator wrote is in one list, in the Brain, with what was asked, how far it got and its orders. Start it, change it in plain fields, follow its swarm, make a workflow of it, or delete it. A plan you started stays started when the window is closed and opened again.
- Brain: delete a note, several notes or a folder from the list, from the bar of the note or with the Delete key. Undo is on the screen at once, and deleted notes can be put back for 30 days.
- The Orchestrator works by the rules its owner keeps in files, and knows what they already decided (`KEPLER_OWNER_RULES`, `KEPLER_OWNER_DECISIONS`). Only while nobody else is in their organization, only for them in person, and such a conversation stays on Claude.
- Library: the skills and the prompts of the machine, in the Brain. Read them, change them, delete them and take them back; write a new one from a sentence, or from a plan that worked. The files stay where your other tools read them (`KEPLER_LIBRARY_DIR`). In the chat, `/` finds them by name or by what they do, and a message that starts with the name of a skill is answered following it.
- Swarm: the right panel shows the swarm of a run in five tabs. Overview has the goal, where the work ended up and each order with its three steps, handed in, checked and reviewed. Board is what the Orchestrator, the workers, the checks and the reviewers said to each other, with search and a filter. Members, Graph and Raw follow. The graph is a hive that can be played back from the first order, at an even or a real pace. The title opens every swarm and everybody at work. A run records the whole order it sends, never the settings of the worker.
- Talk to the computer: `kepler-voice` wakes at its name or at a key, understands speech on this machine, acts through one agent and answers aloud. What cannot be undone waits for a yes from the microphone or from the button; secrets and payments are refused. In the Omarchy bar: one line at the bottom of the screen while you talk, and a console with the conversation on the icon ([crates/voice](crates/voice/README.md), [decision 0039](docs/decisions/0039-one-voice.md)).
- The desktop app opens a page or a project named on the command line, also when it is already running: `kepler-desktop '#board'`, `kepler-desktop '#project=my%20app'`.

### Changed

- Brain and plans, with many notes in them: a vault has one colour in the list and in the graph, in both themes. A long name takes two lines instead of dots, and no button lies over a name. In a plan only what starts it is in colour, and a goal is shown whole.
- One rule decides who opens a project, for every page and every route, the sessions of its agents and the live events included. What belongs to no project stays with the whole organization.
- `KEPLER_COMPILE_HERE=off` now holds for everything Kepler starts, in every project: workers, chats and terminals find no Rust compiler, and `cargo run`, `doc`, `bench` and `install` count as compiling too. It stops an agent that compiles out of habit, not one that goes round it on purpose by naming the compiler itself; `cargo metadata` works only with `--no-deps`. Agents also give way to the rest of the computer when it is busy.
- Brain: it opens on the note you read last, or on one named Home, with its folder open and the others closed. The name of a note is its title, the properties at its top read as properties, a list is indented, and search puts names first. Import, export and the check of the notes are in one menu. The graph has a colour for each folder, names on the notes everything points at, and leaves out notes with no links until you ask.
- Market: the text of a row opens what it is and the button on the right acts on it, also from the keyboard. Descriptions are readable, the sheet of a plugin says each thing once, and Create and Add are in view without opening a section.

### Fixed

- The app opens again after signing in: the address of a conversation was read after the sign-in screen, and React stopped every page (error 310).
- Teams: the plugins ticked for an agent are now given to it. Before, only their names were written in its
  instructions. The skills of your library can be chosen too.
- Skills of the library are known by the name of their folder everywhere, so `/name` in chat finds one whose file
  has another title.
- Projects: the whole home folder is refused as the folder of a project.
- Plans: an order for a file that does not exist yet starts at once. The Orchestrator used to ask first, also when the owner had named the file.
- The voice no longer refuses a command as if it read passwords because it names the voice itself: it can look at its own help and hand its own fault to a coding agent, after a yes.
- Chat: the lines the Orchestrator writes between one step and the next are in the language of the message.
- Agents: a board card that no agent took is no longer counted as an agent at work.
- Interface: one scale for text, corners, spaces and the size of what you press, written in `DESIGN.md` and kept by a test. The title of every page starts on the same line.
- A window made narrow no longer closes the sidebar for good: it comes back when there is room.
- Library: a description in quotes shows without backslashes.
- The agent of the voice ends with it, also when it falls. After a stop it could stay on with what it had read.
- The voice no longer says "done" when the program it started failed at once.
- The voice starts on the processor when the graphics card is full. It ended and tried again every five seconds.
- No browser and no proxy keeps an answer of the API that does not say how long it is good.
- An agent that starts waiting for you is announced as waiting. The message said that it had finished, and the number in the title counted queued work.
- The voice looks nothing up outside once a conversation has read something private, refuses to send what does not say who gets it, and asks before a tool whose name it does not know.
- The Brain shows what the reviews taught: a defect found in a file, with its proof when a later review passes. A press keeps it, and every agent of the project follows it.
- Try a skill before you keep it: three requests answered with it and without it, and a judge that is not told which is which.
- Notifications while Kepler is closed: Settings turns them on for a device, sends a test and chooses what is worth one. The server could send them and nothing asked for them.
- The list of models opens at once on the last one known, and a newer one is asked for behind it. A slow or silent CLI held every opening for eight seconds.
- The interface opens with a quarter of the bytes: files travel compressed, and the pages behind the first one come while nothing else happens.
- The README starts Kepler with commands that exist, `make web` reaches the API and listens only on this computer, the container serves the interface, and the benchmark no longer starts a server that was removed.
- A note that holds a secret can be deleted. The check that keeps secrets out of the Brain used to refuse the deletion too.
- An OpenCode agent that was stopped no longer starts again by itself when OpenCode restarts. Kepler's agents keep their sessions in a database of their own. The one exception is a provider you signed in to with an account rather than a key: its sessions stay in yours, as before. A session born before a key was changed can still be resumed.
- Brain: after a rename every link still opens the note it opened before, also when two notes share a name. Search finds the words in any order.
- Swarm: an accepted order says nothing of the attempts that were refused, and an order with the name of a member is not taken for it.
- Brain: a large vault no longer freezes the page for seconds each time a note opens. Links are the ones somebody wrote: a note is no longer joined to every note whose name it happens to contain. A link with a path, a heading or a Markdown file finds its note, a picture is not a note to write, and the notes of a project you left never replace the ones on screen.
- A plugin says the same thing in the list and in its sheet. A search never shows what the last one found.
- Undo of an edit also takes back, on screen, the edits accepted after it on the same file, and says when it cannot tell if the file changed.

## 0.8.0 - 2026-12-23

### Added

- Backups of your other servers: encrypted before they leave, on another machine, and called proven only after they were restored and every row was counted. The Cloud page shows both dates and starts a new copy after your password ([decision 0037](docs/decisions/0037-server-backup.md)).
- Costs on the Cloud page: the monthly price of your own servers, and what Google Cloud says was spent, with an estimate of the month that is always called an estimate ([decision 0038](docs/decisions/0038-cloud-costs.md)).

### Fixed

- Brain graph: a note's name no longer covers a dot or runs off the screen. Long names take two lines and keep their end, so notes that start alike can be told apart.
- Leads and direct chats on Claude no longer read the personal `~/.claude/CLAUDE.md` of whoever runs the server: only the instructions of the project apply.
- Landing page: the example address of the database is shown as written, not hidden as an email address.
- The app in half a screen and on a phone: every page starts on the line of its title, buttons on a phone are at least 44 pixels, empty columns of the Task board make room for the ones with cards, and the last row of cards in Automations and Market is full. In Brain, the sentence above Plans no longer covers its fields on a phone.
- Landing page: half a screen is laid out as one centred column. No card stands alone in a row, the flow shows its five steps, commands use the full width, and on a phone every button is at least 44 pixels.

### Migrations

- `0085` (additive): the prices of your servers and the last bill read.
- `0086` (additive): who set the server up, and which answers were written with the owner's rules.

## 0.7.0 - 2026-12-23

Kepler works on several projects at once. Each has a lead that plans, starts and checks its work, and one
Inbox holds what waits for a person.

### Before you update

- Back up the database. Four migrations run when the server starts, 0081 to 0084, and all of them only add.
- If you used the Cloud page, install the Cloud plugin from the Market: the page is off until then. Keys and history stay.
- Kepler now starts three agents at a time over all the projects. Another number is `KEPLER_MAX_AGENTS`.
- Accepted work is saved and pushed on the working branch of its project, `dev` until you write another. A project without that branch on its remote does not start, and says why.

### Known limits

- Restarting a service on another server was proven with a real SSH server in the tests and with the password window's rules on a clean Arch system, not yet on a server in use. Begin with a service you can afford to stop.
- There is no backup, no release and no cost of your own servers on the Cloud page yet ([the plan](https://github.com/autcir/kepler/issues/390)).

### Added

- A lead for each project: one conversation that plans, starts and checks the work there. The Orchestrator sees where every project stands, splits a request among the projects and writes to their leads. "Talk to the lead" is in the menu of a project.
- The working branch is a setting of each project, `dev` until another is written. Agents start there, and accepted work is saved and pushed there and nowhere else. A project whose branch is not on the remote, or whose folder is on another one, does not start and says why. `main` and `master` cannot be chosen, and Kepler never makes a branch on a remote that has others.
- Where Rust is compiled is a setting of each project: this computer, or a server written as `user@host`. Kepler stops if the server lets it in as anybody else. A check that runs cargo is then sent there with the files of the task, and its output and exit code come back. The dependencies are downloaded first, without running anything of the project; then the check runs in `bwrap`, with no network and nothing in sight but the Rust tools, the system libraries, the public certificates and its own folder. Without `bwrap` it fails. The worker does not reach the server and is told not to compile here. Only a person can set it. `KEPLER_COMPILE_HERE=off` is for a computer that must not compile: an order that runs cargo does not start there until the project has a server.
- One list of what needs a person, over all the projects: the Inbox. A lead asks there for a release, money, something for a customer or a deletion, and the answer goes back to it. A merge or a discard that waits for a yes in chat is there too. Each row names its project, and the number beside Inbox is the length of the list.
- The work of a lead's team that passes its check and its review is saved on the working branch by itself: the one chosen for the project, else `dev`. A project without either does not start and says so. A folder on another branch or with changes of its own is not touched, and the run says why. The working branch is then scanned with gitleaks and pushed, never another branch and never by force. Work that could not leave the machine, for want of a remote, of the scan or of the push, is shown as not safe in the run and in the alerts.
- A check that cannot fail is refused: when a worker adds or changes a test, Kepler breaks the changed code on purpose and runs the check again. If it is still green, the worker has to try again. The reviewer is also told which check ran.
- Work that no check looks at is marked as not proven and never shown as passed: a change without a test that stays green when it is broken, one with nothing to break, or one whose check fails on broken work without a failed test, as a compiler does. A request for a release always says how many there are. It is still reviewed and saved.
- Work that was not accepted is shown as present only on this machine, with its folder, in the run and in the alerts. Kepler never deletes it by itself.
- More than one terminal in a project, each named after the program in it; each project keeps its terminal panel open or closed.
- One limit of agents for the machine, over all the projects: `KEPLER_MAX_AGENTS`, three by default. Answers in chat, workers, reviews and agents opened in a terminal count; the others wait in a line shown in the sidebar and in the chat.
- Each agent and each terminal runs in a systemd unit of its own with a memory limit (`KEPLER_AGENT_MEMORY_MAX`, 4 GiB), where a user's systemd is there.
- "Why" on an answer of the Orchestrator: the Brain notes and lessons it read, the blocks of its instructions with their size, and how many earlier messages it saw. Titles of the owner's private notes are counted, never shown.
- A package for Arch Linux and Omarchy among the files of a release, from the same AppImage (`scripts/arch-package.sh`).
- `kepler-mcp --http 127.0.0.1:PORT`: one process answers every agent of the machine, behind a token, instead of one process per open folder.
- `KEPLER_TEAMSWARM_CHOOSES=1`: an order with `model: auto` asks TeamSwarm which free model answers now and starts with it. The models of `KEPLER_WORKER_MODEL` stay behind it as fallbacks, and answer alone when TeamSwarm names none.
- `kepler-host`, a small program for your other servers: an SSH key that starts it can read the state of the server and restart the services you listed, and nothing else ([decision 0034](docs/decisions/0034-kepler-host.md)).
- Your other servers on the Cloud page: what each one says, its services, and Restart. Their keys belong to another account of the computer, which `scripts/install-keys.sh` sets up once, and a restart asks for your password ([decision 0035](docs/decisions/0035-kepler-keys.md)). An agent can read a state and cannot restart anything.
- Google Cloud machines, with or without a GPU: the price first, line by line from Google's own list, then make, start, stop and delete. The machine is made only at the price that was accepted, stops by itself after the hours you choose (four are proposed) and is deleted only by writing its name. Only an owner or an admin can, never an agent. A ready setup installs ComfyUI with the Wan 2.2 5B models on a machine with a T4.
- Browser, a plugin of the Market: a hidden browser for the agents on the sites a person lists, at one of three levels: look, ask before every action, act. It types no password, opens no other site, and can open yours signed in with cookies that are kept sealed. Agents cannot change its rules. What an agent asks to do there is first in the Inbox, and leaves when nobody waits for the answer.
- Answers read aloud: with `KEPLER_SPEECH_COMMAND` the chat has a button that reads the first two sentences of each answer with a program of your own machine, never the code or the lists. The same button stops the voice, and so do a new message and the microphone.
- "Write the documentation" is in the + of the chat, and as `/docs`: one page for who arrives and one drawing of the parts, with a check that every path they name exists.
- Six plugins of the Market that were a promise now work. Two bring skills by Anthropic and by OpenAI, from a fixed commit. Four read the OpenAPI documents, the SQL migrations, the Dockerfiles and compose files or the style sheets of a project and say what is wrong, with the file and the line. "Check" is in the sheet of the plugin.
- The code map of a project: its folders and an arrow from the one that uses to the one that is used, read from the imports of Rust, TypeScript, JavaScript, Python and SQL. A folder opens on its files, a file on what it uses and who uses it, and a search finds a file, a function or a table. A folder on it opens a map of its own.
- Spending limits work: the money the orders cost this month counts against the limit of everything or of a project, and once it is reached no other order starts. Before, a limit was saved and never read. The most an agent may cost per order reaches Claude Code.
- "Bring in a list" on the Task board: the boxes of a Markdown roadmap become cards under their heading, with their state. Doing it again adds only what is new and leaves the cards on the board as they are.
- "Edit team" saves the team as one file and brings one in: roles, instructions and skills, never commands or keys. The instructions of new agents are shown before they are added.
- "Take this work back" on a run whose work was saved: a new commit undoes it on the working branch and is pushed. What came after stays, and when a later change stands on it nothing moves and the reason is shown.
- The Brain says which notes need a hand: empty, never read by the agents, two with one name, a link to nowhere, not changed for six months. It also saves as a folder of Markdown files that Obsidian opens.
- "Made by Kepler" in the Market: parts of Kepler that are plugins, off until somebody installs them.
- A person can delete their account (`DELETE /api/v1/account`). A workspace nobody else is in goes with it; in the others the shared work stays, and the address, the id and the name leave every row. The only owner of a workspace with other people makes another owner first, and an agent can never ask for it ([decision 0036](docs/decisions/0036-deleting-an-account.md)).

### Changed

- A reviewer that says no without a reason has given no verdict: the next model is asked. It used to refuse the work, and nobody could tell why.
- An order that changes code does not start when its check only reads the code, as `py_compile` and `node --check` do.
- A reviewer that stands behind the first is tried on two works whose verdict is known, one right and one wrong, before its first vote. One that gets either wrong does not vote.
- The Orchestrator and the leads are told how to divide work: one order unless a part stands alone, by piece of the product, one owner for each file ([decision 0032](docs/decisions/0032-ten-rules-for-several-agents.md)).
- Cloud is a plugin. Its line is in the sidebar only while the plugin is installed and on; before that its routes answer that it is off. Keys and history stay. If you used the Cloud page, install Cloud from the Market.
- An agent connected through the MCP server cannot answer an approval any more: it asks, a person decides.
- A worker and a reviewer started through OpenCode no longer read the owner's global instructions and
  skills: only the `AGENTS.md` of the project and what the order gives them (#400).

### Fixed

- The sign-in page and `GET /api/v1/auth/status`, which anyone can read, no longer name a workspace.
- A program that ignores the end of its terminal is ended after three seconds. It kept running, unseen, and the server could wait for it for ever when it stopped.
- Choosing another project no longer stops the first one: its terminal keeps running and is found again with what it printed, and its answer in chat keeps being written. A terminal ends only with "End terminal".
- In a project with no folder on this machine the Orchestrator answers, without tools, instead of refusing the message.
- A plan starts in a project whose folder was attached and not indexed yet.
- An order whose second `---` is missing or at the end is read as it was meant, and a plan of a lead that was refused is shown as failed.
- An order that cannot be read is sent back to the model once, then the answer is shown as failed with the reason. It passed for done and nothing started.
- A model endpoint with no free place is asked again for up to half a minute. The answer was lost at the first refusal.
- An action that a model writes inside a code block is shown as not done. It was ignored in silence, while the answer said it was done.
- A correction asked to the model starts only work on the files of the refused plan. An older order of the conversation could start again in its place.
- State labels have their colour again, and a run at work no longer says that it waits for the machine.
- The Orchestrator counts the requests of the leads among those that wait for the owner. It said zero.
- A list and its details are one above the other when an open side panel leaves them little space. The words of the list broke letter by letter.
- An answer whose program fails or is ended after the first words is shown as failed, with the reason, and no longer as complete.
- After a restart of the server a project opens a new terminal, instead of stopping on the error of the one that is gone, and no longer asks for that one.
- A terminal with a program in it is never ended by Kepler, neither to make room for a new one nor after a silence. At the limit (12 per person, or less than 1 GiB of free memory) the new terminal is refused and the open ones are listed with their project and a button to end each.
- Stop ends the answer on the server too: the model, its CLI and the commands it runs. What was written stays in the chat.
- A failed answer says why at once, also after a reload, instead of looking at work for eleven minutes. An answer cut by a restart says so.
- After a reload the sidebar still knows which projects are answering. A new, changed or deleted card and the start and end of an answer reach every open page.
- A page reloaded while an answer is being written shows it at work, then its text, instead of an empty answer.
- While one conversation answers, the other projects keep updating and accept messages. The sidebar shows a state for every open project.
- Keys typed quickly in the web terminal no longer change order.
- The spoken-command program is `kepler-desktop-control`. As `kepler-desktop` it replaced the launcher of the app, and the menu icon opened nothing. `install.sh` keeps the launcher it finds, the Arch package no longer installs a `kepler` that hides the command-line client, and CI refuses two programs with one name.
- A launch from the menu that cannot start says why in a notification.
- The `.deb` asks for the ALSA and GBM libraries. On a minimal system 0.6.0 installed and did not start.
- The model button names the model that answers. In a project with no model picked it showed the configured one while Claude Sonnet was answering.
- A folder with the name of another folder of the workspace is refused with those words, and goes in under
  another name. It answered "Internal server error".
- A worker or a reviewer on OpenCode is no longer stopped as silent after two minutes while its model is
  writing a long answer or a long file: OpenCode prints them only when they are complete. While a request to
  the model is open it has ten minutes.
- A long path in a request of the Inbox goes to the next line on a phone. The end of it was cut, in a request to delete a folder.
- An agent with the memory graph of the Market keeps one memory for each project, in Kepler's own data folder. It was one file for every project, inside the package, gone with its next version. An agent with Chrome DevTools opens no window on your screen and has a profile of its own, unless you gave the command an option.
- The reviewer reads the steps of the order and when the work is done, not the goal alone. It refused good work for tests nobody had asked for.
- "Architecture and files" of a project showed the same drawing for every repository, with no links, no routes and no tables, whatever the code said. The code map takes its place, and `/projects/{id}/intelligence` is gone.
- A Google Cloud project list or key that Google refuses is said on the Cloud page. It used to look like an empty list.
- A list of Google Cloud machines longer than one page is read to the end: the page token was written wrong in the address.
- The Cloud page said that the firewall was on wherever it was installed. It says on or off only when the firewall says so, and "not known" otherwise; the same holds for the other services.
- The machine Kepler runs on needs a look when its disk is 85% full, and is unwell at 95% or when its firewall is off, with the reason. It was always "Running".
- Searching the MCP registry and Open VSX works in the browser: the words typed were ignored and the list was always empty. When the registry does not answer, the page says so.
- The form of a new mandate names each of its fields, and the fields of every form have space between them.
- Saving a team keeps its monitor and the budget of each agent. The monitor left the team and the budgets were cleared, without a word.
- A card blocked by the reviewer says what the reviewer wrote. It said "succeeded", in red.
- A session started from an agent, through the API or the MCP server, answers: it waited forever for input that never came.
  It works in the folder of its project, no longer in the one the server was started from.
- Every tool of the MCP server says which fields it takes. Eighty of them asked for a body and said nothing about it.
- "Open task board" in the menu of a project opens the Task board, no longer an older page.
- "Edit team" opens the simple window from the top bar and from the menu of a project, no longer the old table. With a large team the window scrolls and "Save team" stays in sight. The reviewer of a saved team is shown, no longer "None".

### Removed

- The small web server inside the desktop app, and `express` with it. The calls it answered (updates, GitHub, Docker of this computer) work as before.
- `GET /api/v1/chats`, `/api/v1/sessions`, `/api/v1/workspace/chats` and `/api/v1/workspace/sessions`: doubles that no client called. Use `/api/v1/brain/stream/sessions`, `/api/v1/brain/sessions` and `/api/v1/herdr/sessions`.

## 0.6.0 - 2026-12-21

### Added

- `kepler_read_doctrine`: an organization's rules and lessons in one place, for every agent through the API and `kepler-mcp` (decision 0029).
- `import-brain`: copies a Markdown vault into the owner's private Brain, with notes and links counted before anything is saved, and rules files into the doctrine.

### Changed

- An agent works in its own copy of the project on `dev`, made once and reused, and pushes there. A terminal session, a direct conversation and a step of a Brain plan no longer add a worktree and a branch (`kepler/mission-*`, `kepler/chat-*`, `autcir/*`) to the project's checkout ([decision 0028](docs/decisions/0028-one-working-branch.md)).
- An order of the swarm and a workspace opened from a task work in their own copy of the project: no worktree and no branch are added to it. Merge, Diff and Discard work as before.

### Removed

- The last mentions of Convex in the desktop environment example and Content-Security-Policy; the third-party notices list the packages that ship today.

### Fixed

- `scripts/start-local.sh` names models that answer: the default chat and review model was no longer served, and the first worker model did not reply.
- `KEPLER_MCP_TAGS` limits an agent for real: with tags set, `kepler-mcp` no longer offers `kepler_request`, which could reach every other route.
- A plan launched before a project is pressed in the sidebar (always the case on a phone, where the sidebar is closed) is no longer refused with "Choose a project": the thread and its plan cards act on the project the composer shows.
- A refused launch keeps its reason on the plan card ("The workers did not start: …") until the next try, instead of a toast that disappears while the card looks untouched.
- A worker's second attempt reads "Worker retried · attempt 2" in the run activity, instead of a second "Worker started" line.
- A failed worker reads "exit code 127", not the `Some(127)` of the Rust debug format.

## 0.5.0 - 2026-12-21

### Added

- The Linux release builds on CircleCI. A `v*` tag runs the `release` job, which checks the tag against the version, builds the AppImage and the deb, verifies them, and stores them with `SHA256SUMS` and the SBOM as artifacts; it holds no GitHub token. `scripts/release-stage.sh <tag> <job-id>` stages the draft release from the maintainer's machine after checking the commit and the sums, and `scripts/release-stage.test.sh` covers it in the hygiene job. These builds carry no attestation, so the in-app updater refuses them until Actions is back; `scripts/install.sh` installs them.

- `scripts/install.sh`: one command installs the desktop app on Linux x86_64 (`curl -fsSL <raw URL> | sh`). It downloads the AppImage of the latest release, checks it against `SHA256SUMS`, installs it under `~/.local` without sudo, and writes nothing when the checksum differs. `scripts/install.test.sh` tests it against a fake release and runs in the hygiene job; the landing and the README show the command.

- A CircleCI configuration (`.circleci/config.yml`) with the same five checks as the GitHub workflow: hygiene, Rust control plane, landing page, desktop app and the PostgreSQL gates. Jobs halt as passed when nothing they cover changed against `dev`, the Cargo registry and `target` are cached by `Cargo.lock`, and PostgreSQL runs as a secondary container. It is a second, independent runner for the checks, so a pull request does not depend on hosted GitHub minutes.
- A local gate. `.gate` lists the checks with the paths that trigger them, and `scripts/gate.sh` runs only the ones a branch touched, skips the rest out loud, fails a step whose required variable is missing, serializes heavy work, and records the result as a `local-gate` commit status on the exact sha. `scripts/gate.sh merge <pr>` merges only against that status and refuses when a CI job really ran and failed. It exists so a pull request does not wait on, or pay for, hosted CI minutes.

### Changed

- The release toolchain's `tar` is forced to 8.0.2 (override `tar@7`), which closes the 20 open node-tar advisories. It is used only by electron-builder and node-gyp at build time; the AppImage and the deb build with it. The `glob` and `minimatch` advisories stay open: the only patched lines (14 and 11) have another API than the copies electron-builder's asar loads, and they never run in the app.

- The landing page and the README tour show the current interface: a real run (request, order, worker, checks, second-model review, diff, Merge), recorded on a throwaway project. The hero is that run, a new section shows Catppuccin Mocha and Latte side by side, and the single-column bento no longer overflows a 390 px phone.
- The collapsed rail carries the same destinations as the sidebar, and its Inbox icon lights when the Inbox is open instead of when Automations is.

- Pressing a project in the sidebar opens its chat, as in Antigravity: the latest chat linked to the project, or a new conversation when it has none. It used to only focus the project (and a second press unfocused it). Double-click still opens the project settings.

- Two themes instead of nine: Catppuccin Mocha (dark) and Catppuccin Latte (light). A workspace that had saved one of the other seven opens in Mocha.

- Dependencies: `reqwest` 0.13 (the control plane turns on its `form` feature), `tree-sitter` 0.25 with `tree-sitter-python` 0.25. `utoipa` stays on 5: version 6 rewrites nullable fields in `contracts/openapi.json`, so Dependabot no longer proposes its major bump.

- A finished report is shown in the plan card as formatted text in a block that scrolls, instead of one long plain paragraph.

- A refused plan is corrected once before the owner sees it: Kepler sends the reasons back to the model and plans from the corrected orders. A task shows `running` while its worker runs (the card read "Waiting" until the end), a report may name the paths it reads, and the chat topbar drops the "Project" and "Team" words and moves the repository and branch into the title tooltip.

- The Orchestrator no longer refuses its own read-only plans. A `report` order needs no `files:` perimeter (the validator demanded one while the prompt said a report changes nothing), a refused step is marked rejected with no launch button instead of "Ready", and the prompt tells the model to say what it proposes, not that something is running or was created, since the plan card shows what happened.
- The repository moved from the StudioCentOS organization to `autcir/kepler`. Links, the Arch package, the updater, the release attestation check and the landing page point to the new path. Releases signed before the move carry the old signer workflow.

- The left sidebar is two entries and a tree. At the top, New chat and the Inbox, with one number on the Inbox for everything that waits for you. Then the projects, each one a name and a state dot, with its actions on hover. At the bottom Brain, Cloud, Automations, Task board, Market and Settings, all in view. The Needs you counter in the top bar and the live text on every project row are gone, and the collapsed rail names its destinations instead of showing seven bare icons. The Inbox is a page of its own with one list: past decisions and new requests are folded away, and an empty signals panel is not shown. Sidebar rows are 30 px and 13 px text instead of 40 px and 14.5 px.
- The worker model of an `auto` order is chosen per role. Each finished task now keeps the role of its order (its vertical, else its kind), and the router draws from that role's first-attempt history: the project's own numbers once it has three tasks of the role, the organization's numbers until then, and everything the project has done when the role has no history at all. One chain per role per dispatch, instead of one for the whole run.
- Claude Code answers in the chat itself and decides by itself whether a request is small or big. A small one it does in a worktree of the conversation. A big one becomes numbered orders and Kepler starts the team on them, with no mode to choose and no command to type. The mode menu is gone from the composer.
- A direct conversation with Claude Code now carries Kepler's own tools: runs, tasks, agents, projects, repositories, herdr sessions and the Brain, through `kepler-mcp` and a token that the server signs for the turn, that lives 15 minutes and acts as a member at most. The CLI is told it coordinates a team: do small jobs itself, split big ones into orders for workers, review before merging, read the project's lessons first and write a lesson when a run ends. Sign-in, billing and account tools are left out.
- With Claude Code selected, the chat talks to Claude Code itself: it works with its own tools in a worktree of the conversation, and its text and tool steps stream into the normal thread as soon as they exist. Later messages resume the same CLI session. Nothing shows a terminal. The other CLIs still show their own screen in the thread until their output is read the same way.
- The chat opens in "Direct with the CLI" by default: the CLI you pick (Claude Code, Codex, OpenCode and the others) is the conversation. Its screen streams in the thread, your next messages go to the same session, a question it asks becomes buttons (yes, no, enter, escape, up, down), and the conversation survives a reload. "Kepler Orchestrator" stays one tap away in the same menu.

### Fixed

- An order without a `verify:` command is refused when the plan is shown. The dispatcher refused it at launch while the validator accepted it, so the card offered Launch workers and the launch failed with a 502 seen only in a passing toast. Now the correction round asks the model for the command, and the card shows the plan as rejected (#358).

## 0.4.0 - 2026-12-20

### Added

- `main` and `dev` are the only branches ([decision 0027](docs/decisions/0027-main-and-dev.md)): work merges into `dev`, `main` holds releases. Both are protected, secret scanning with push protection is on, and a weekly Dependabot pull request per ecosystem opens against `dev`.
- The Orchestrator drives coding CLIs from the chat: `session_start` opens one of the CLIs the owner already has a subscription for (Claude Code, Codex, OpenCode, Gemini and the rest of the catalog) in a terminal that stays alive, `session_send` types into it, `session_read` says whether it is working, waiting for the owner or done and shows its last lines, `session_key` answers a prompt that asks for a key, `session_stop` closes it. A session can be named by id, title, project or "latest". Proved on real CLIs: OpenCode on a free model fixed a bug in its own worktree and its state survived a server restart; Claude Code stopped at its trust question, was reported as waiting for the owner, and was answered from the chat.

### Fixed

- The Herdr client was written for an older Herdr and failed against 0.9: `agent.start` and `agent.get` answers are now read in their nested form, `agent.prompt`, `agent.get`, `agent.wait`, `pane.send_keys` and `pane.split` send the field names the current API asks for, a first prompt waits for a freshly started CLI to be ready, and a read falls back to the visible screen while the CLI is still starting. Before this, opening a session reported the socket as unreachable and its state never updated.
- Reading a CLI screen that holds a box drawing character next to a token count no longer panics the server.

### Removed

- Dated audit reports and screenshots under `docs/audit` (the market audit that `SECURITY.md` cites stays), `docs/outcomes`, `docs/research`, the six-vertical `config/roles` and `config/verticals` files that the twelve verticals in `agents/models.rs` replaced, `scripts/start-orchestrator.sh`, and two client modules nothing imported (`modelChoices`, `backgroundTasks`). `docs/audit/RUST-ONLY-PLAN.md` now says where the Rust-only work really stands: the Node server is already gone.

### Added

- The Orchestrator can now stop workers, merge or discard a result branch, and approve or reject a request on its own, from the chat. The server runs these, so they work for any client, with or without a window (a voice client, a script). Stopping runs at once. Merge, discard, approve and reject wait for you: the answer shows a card with Confirm and Cancel, and nothing runs until your own session confirms it (a confirmation is good once, for ten minutes, and text the model read cannot give it). Migration 0079 widens the allowed event kinds of the chat turn; it only adds two values.
- A plan in the chat now has a second button, "Compare 2 models": it runs the same plan with two free models at once and shows the results side by side, each with See changes, Merge and Discard, so you keep the one you prefer.
- The project list on the left says what is happening in each project ("2 working", "1 needs you").
- `kepler` can now drive a running control plane from a shell: `whoami`, `projects`, `team`, `brain`, `ask`, `tools`, `call`, and any `/api/v1` path, with the session rules and redaction of `kepler-mcp`. `kepler login` signs in once and keeps the session in a private file; `kepler logout` forgets it. See [docs/agent-cli.md](docs/agent-cli.md).
- The Orchestrator now sees up to three finished plans of the same project that are most like the request (every task done with passing tests and a review OK), so it picks agents and sizes orders as the plans that already worked. Nothing is stored apart from the runs, tasks and reviews that already exist, and no plan from another project is ever shown.

### Fixed

- When a plan runs with two models side by side, the "Task progress" bar above the columns is gone: it listed the same tasks a second time.
- Two launches on a repository that was not indexed yet no longer collide: the second one used to fail with a database error (HTTP 502) while the first one kept running with no card in the chat.

### Changed

- The right panel shows who is working and the browser, and opens by itself when someone starts working or needs you. The review documents appear only when there is something to review; the capability, model, mandate and daemon tabs are gone from it, and the model tools and the autonomy gate moved into collapsed sections of Settings (Models, Runtime).
- The task board has one toolbar row (project, views, search, a Filter menu) and no separate "New card" field: each column has its own +, also on a phone. Goals show only an "Add a goal" button until there is one.
- The top bar shows a "Needs you" counter when a card or agent waits for you, and no longer has a theme button (the theme stays in Settings). Brain opens on a note, with the folder import behind one button and the note's properties closed until asked for. The "add project" row shows only when there is no project at all.
- The Orchestrator can now move a card to another column, delete a card (after your click) and stop the workers of a project from the chat, by the exact card title. Two cards with the same title are never touched by guess.
- Launching workers with an order the dispatcher would refuse (for example `kind: review`, which the Orchestrator prompt used to offer) now answers 422 with the reason and leaves no run waiting in the queue; before, it answered a 502 that a proxy turned into an empty error, and the run stayed queued for ever. A launch that fails after the run exists marks it as failed.
- A worker that finished with a branch now shows three actions on its card in the chat: See changes (files, lines and the diff), Merge and Discard. Merge and Discard ask for a second press before they act. The workspace endpoints now also accept the worktrees a swarm run creates for this same repository, which they refused before ("must reside inside .kepler-worktrees/").
- A new order kind, `report`, for work that changes nothing: running tests, audits, reading code. The worker runs read-only, the order succeeds when its `verify:` command passes, no reviewer is needed, and what the worker wrote is kept as the evidence. Before, such an order always ended `failed` with "worker produced no changes".
- On a phone (520 px and narrower) the top bar no longer runs its buttons into each other: the "Needs you" counter shows just the number, the project and team names are shorter without their dots, and the terminal and preview browser toggles move to the command palette.
- The first screen of a new conversation now says what you can do and what is running. Four starters (fix what is failing, review the last changes, add a feature, explain the project) put a ready sentence in the box; a strip above the box shows what is working or waiting for you, by what it is doing and not by model name, and opens the panel. Projects with no run yet are offered on that screen too, so a new project is no longer a dead end that shows "No project". The page enters with one soft motion and respects reduced motion. The "finished" message names the work, not the model.

## 0.3.0 - 2026-12-19

### Added

- Task cards form a tree of any depth (`parent_id`, `position`), with Board, Tree and Focus views, drag and drop,
  filters and a move endpoint (`POST /api/v1/tasks/{id}/move`).
- Project goals, linked to cards, with progress.
- `GET /api/v1/account/export`: the signed-in person's own data as JSON, without secrets.
- `/ready` and `/api/v1/ready`: readiness that checks the database.
- `scripts/backup-db.sh` and `scripts/restore-db.sh`, with [docs/backup.md](docs/backup.md) and a CI step that
  restores a dump into a fresh database.
- Dependency vulnerability gate in CI (`scripts/osv-scan.mjs`, accepted risks in `.osv-accepted.json`).
- Releases carry `SHA256SUMS`, an SPDX software bill of materials and build provenance attestations.
- The Market lists what is really installed, with the real workspace-gate names (audit:
  [docs/audit/MARKET-AUDIT-2026-12-19.md](docs/audit/MARKET-AUDIT-2026-12-19.md)).

### Changed

- The server drains in-flight requests on SIGTERM as well as Ctrl-C.
- Every response carries `X-Content-Type-Options`, `Referrer-Policy` and `Cross-Origin-Opener-Policy`; HSTS is
  added when the proxy reports HTTPS.
- **The server refuses to start without a vault key** (`KEPLER_ENCRYPTION_KEY` or `KEPLER_VAULT_KEY_FILE`).
  Set `KEPLER_ALLOW_EPHEMERAL_VAULT=1` for a throwaway instance whose sealed secrets may be lost.
- The container image runs as a non-root user with its vault key in the `kepler_state` volume, and compose
  requires `POSTGRES_PASSWORD`.
- The push sender no longer follows redirects.
- CI runs every PostgreSQL-backed test file, not only three.
- Vite 7.3.8 and patched `semver` and `cross-spawn`; the unused `electron-updater` dependency is removed.
- The release guide and `SECURITY.md` describe the system as it is.

### Migrations

- `0076` to `0078` (additive): card keys per project, project goals, the task tree.

## 0.2.0 (tagged, never published)

First version with the Rust control plane, the Command Center web client and the Electron desktop app in one
repository. See [ROADMAP.md](ROADMAP.md) for what each milestone proved.
