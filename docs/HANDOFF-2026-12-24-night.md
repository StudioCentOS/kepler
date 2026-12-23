# Handoff, 2026-12-24 night

## State

| Item | State | Proof |
|---|---|---|
| `dev` | `475ccd5` before this page, CI green 6 of 6 | `git log -1 origin/dev` |
| Owner's local Kepler | trial build of `475ccd5`, marked on every page as not 0.8.0 | hash of the running program, migration 85, no row lost in 111 tables |
| Way back | previous program and a dump taken with the services stopped | restore and start of the old program tried on a copy, never on the live instance |
| 0.8.0 | not released: pull request 401 stays a draft until a trial day passes | |
| Trial day | the one of 23 December did not pass; the new one has not started | |

## Market: what a walk with real clicks found

On a separate instance with an empty account. At 1440 px nearly every button of Installed and part of Marketplace
was pressed, each time from a fresh page. At 941 and 390 px only the main screens were opened, so those two widths
still need the full walk. No dead button was found among those pressed; no page scrolls sideways at 390 px.

| # | Defect | Where |
|---|---|---|
| 1 | A click on the name of an MCP server or a skill in Marketplace installs it at once, with no question and no page that says what it runs. | `CustomizationsView.tsx`, `renderCard` |
| 2 | Remove (plugin) deletes at once, with no question and no undo. Uninstall (MCP server) has no question in the code either. | `handleRemovePlugin`, `MarketSections.tsx` |
| 3 | Descriptions are cut to one line: 24 of 28 were unreadable at 1440 px, with empty space beside them. | card grid |
| 4 | An installed plugin keeps the description it had when it was added: the same plugin says two different things in the list and in its sheet. | stored plugin against catalogue |
| 5 | The plugin sheet says name, publisher and version twice, and says the missing credential four times. | `PluginDetailSheet.tsx` |
| 6 | The icon of Permissions sits alone on a line above its title. | same |
| 7 | "Create", "Rules and hooks" and "Add or configure" appear only after a section is opened. | `MarketSection` |
| 8 | A search for a word that does not exist still lists four unrelated registry servers under it. | registry search |
| 9 | Four ways to act on a row (arrow, plus, dots, click on the text) with no visible rule; the clickable text of a card cannot be reached with the keyboard. | `renderCard`, `Item` |
| 10 | A server already installed opens a menu whose first entry, "Installed", can never be pressed. | `renderCard` menu |
| 11 | The back link of the MCP page says "Customizations"; the page is called Market. | `CustomizationsView.tsx` |

Seen on the way, outside Market: the Brain graph opens as one solid disc with some 560 notes; the front matter of a
note is drawn as headings; Settings counts 0 local MCP servers while Market lists 4 installed.

## Why it looks old

A reading of these screens, not a vote. Every section repeats title, counter, arrow and "Show all", so six lists weigh
the same and nothing leads. Tiles have a colour each, tags have four styles, and the sheet mixes boxes, pills and
monospaced text. The side by side with the er0s console and the cold vote have not been done.

## First step

Fix defects 1 and 2 with one confirmation that names what will run, with a test that fails without it. Then 3 to 11
in one change, photographs at 390, 941 and 1440 px, and a vote by somebody who did not make it.

## Still open

- One real er0s interface job done from order to commit inside Kepler: needs the build server and an open er0s `dev`.
- The eleven rows waiting to be seen on the owner's Kepler. Pages opened there read only: Market, Brain, Check the
  notes, Automations, Task board, Settings, Inbox. The rows that need a run, an install or a project were not tried.
- The five first jobs (8, 9, 12, 5, 7), then the whole trial day.
- No date for the move can be given before that day passes.
