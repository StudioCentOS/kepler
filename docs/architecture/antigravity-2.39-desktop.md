# Antigravity 2.39.0: Desktop App Reverse Engineering

Reference document. Every statement comes from an observation made on the shipped package
`/opt/Antigravity/resources/app.asar`, not from external sources.

## What Can and Cannot Be Recovered

| Item | Actual Status | Why |
|---|---|---|
| App JavaScript, readable | **Yes, already so in the package** | `dist/` is `tsc` output, not a minified bundle |
| Function and variable names | **Yes** | `tsc` preserves them; 0 occurrences of minification |
| JSDoc comments | **Yes**, 2,402 blocks | comment source is shipped |
| IPC graph, windows, bridge | **Yes**, extracted with REA and verified on files |
| App source maps | **No**, 0 `.map` files in `dist/` | not shipped |
| Original TypeScript `.ts` files | **No**, 0 `.ts` files | only in the builder's repo |
| TS types, interfaces, generics | **No** | lost in compilation to JS |

In short: the logic reads almost like source, the types do not. No obfuscation to remove.

## Package Identity

- `package.json` inside the asar: `name: antigravity`, `productName: Antigravity`, `version: 2.39.0`,
  `main: dist/main.js`, `description: "Antigravity - Agentic Desktop Application"`
- Pacman package: `antigravity 2.39.0-1`
- Contents: 1,194 files, 202 JS files in `dist/`, 78,161 lines, 2,402 JSDoc blocks, no `.ts`

Two other installations on the same machine, distinct and not confused with this one:

- `/opt/antigravity-ide`: **Antigravity IDE 2.9.0**, VS Code fork (`product.json` with
  `applicationName: antigravity-ide`, `dataFolderName: .antigravity-ide`)
- `/usr/bin/agy`: **antigravity-cli 1.5.26**, the headless CLI

## Connection Architecture

Three levels, all observed.

### 1. Renderer → Main via IPC

The preload exposes **17 bridge names** via `contextBridge.exposeInMainWorld` (some exposed twice,
for the local window and the SSH one: `electronNative`, `desktopMic`, `sshRemote`), the main
registers **102 distinct channels** across 107 registration points. APIs exposed to the renderer:

| API (`window.*`) | Members | Channels | Function |
|---|---|---|---|
| `electronNative` | 67 | 60 | webview, download, JS in isolated world, windows |
| `wcvBrowser` | 32 | 26 | controlled browser (navigate, click, capture, find) |
| `computerPreview` | 25 | 25 | computer control preview and permissions |
| `updaterAPI` | 5 | 5 | updates |
| `sshRemote` | — | — | SSH sessions (local and remote) |
| `desktopMic` | 3 | 3 | microphone |
| `notificationAPI` | 3 | 3 | notifications |
| `storageAPI` | 3 | 3 | local storage |
| `dialogAPI` | 2 | 2 | dialog windows |
| `deepLinkAPI` | 2 | 2 | deep links |
| `wslAPI` | 2 | 2 | WSL |
| `agentAPI` | 1 | 1 | active agent count |
| `logsAPI`, `extensionsAPI`, `ideAPI` | 1 | 1 | logs, extensions authority, installed IDE |

Additionally, `agyMcpAppHost` is exposed from the separate preload `dist/mcpAppViewPreload.js`.

### 2. Local/Remote Guard on 58 Channels

Almost all channels that touch the system verify the sender: if it is remote content
(SSH window) the command is rejected or routed to the remote backend. The comment in the code:

```js
// The tray counts local agents (remote ones outlive quitting).
if ((0, remoteWindowSecurity_1.isRemoteContents)(event?.sender)) return;
```

Same pattern in `extensions:send-authorities`: if the sender is remote, the request goes
through `remoteBackendOf` and without routes responds `is not available in this SSH window`.

### 3. Protocols and Processes

- `dist/customScheme.js`: privileged scheme registration at lines 30, 36, 42, `handle` at 111.
  Literal scheme observed: `plugin` (lines 19 and 84). The other three are dynamic expressions,
  so the runtime value remains unknown.
- `dist/main.js:266`: `setAsDefaultProtocolClient` for the app deep link.
- Child processes, all concentrated: `dist/computerActuator/scriptRunner.js` (spawn with `env: {}`,
  empty arguments, configurable `binaryPath`), `dist/computer/permissionGuide.js`,
  `dist/computer/desktopHelper.js`, `dist/ideInstall/service.js` (unzip/tar/mv to install the IDE),
  `dist/languageServer.js`, `dist/remote/sshPrompts.js`, `dist/wsl.js`.

## Window Security

All 14 `BrowserWindow` instances declare safe options: **10** `nodeIntegration: false`,
**11** `contextIsolation: true`, **11** `sandbox: true`, zero `nodeIntegration: true`.
No `webSecurity: false` found.

Agent control over the browser comes from explicitly denied permissions
(`dist/guestPermissionPolicy.js`):

```js
exports.AGENT_DENIED_PERMISSIONS = new Set([
  'fullscreen', 'automatic-fullscreen', 'pointerLock', 'keyboardLock',
]);
```

Reason, from the file comment: fullscreen lets a page cover the Hub chrome
(tab strip, URL bar, agent overlay), pointer lock and keyboard lock complete the spoof
by hiding the cursor and swallowing Escape and system shortcuts.

Page agents run in an isolated world named `agy_page_agent`
(`dist/guestFramePolicy.js:13`).

## Complete IPC Channel Inventory

#### `agent` — 1 channel

| channel | file | line | registration |
|---|---|---|---|
| `agent:update-active-count` | `dist/ipcHandlers.js` | 477 | `ipcMain.handle` |

#### `app` — 1 channel

| channel | file | line | registration |
|---|---|---|---|
| `app:relaunch` | `dist/ipcHandlers.js` | 649 | `ipcMain.handle` |

#### `computer-preview` — 7 channels

| channel | file | line | registration |
|---|---|---|---|
| `computer-preview:answer` | `dist/computer/previewIpc.js` | 168 | `ipcMain.handle` |
| `computer-preview:close` | `dist/computer/previewIpc.js` | 179 | `ipcMain.handle` |
| `computer-preview:get-active` | `dist/computer/previewIpc.js` | 156 | `ipcMain.handle` |
| `computer-preview:get-active-agent-scopes` | `dist/computer/previewIpc.js` | 164 | `ipcMain.handle` |
| `computer-preview:get-active-agents` | `dist/computer/previewIpc.js` | 160 | `ipcMain.handle` |
| `computer-preview:open` | `dist/computer/previewIpc.js` | 116 | `ipcMain.handle` |
| `computer-preview:renew` | `dist/computer/previewIpc.js` | 171 | `ipcMain.handle` |

#### `deep-link` — 1 channel

| channel | file | line | registration |
|---|---|---|---|
| `deep-link:get-stored` | `dist/main.js` | 449 | `ipcMain.handle` |

#### `dialog` — 4 channels

| channel | file | line | registration |
|---|---|---|---|
| `dialog:get-default-download-dir` | `dist/ipcHandlers.js` | 227 | `localOnly` |
| `dialog:open-workspace` | `dist/ipcHandlers.js` | 216 | `localOnly` |
| `dialog:open-workspaces` | `dist/ipcHandlers.js` | 258 | `localOnly` |
| `dialog:select-download-dir` | `dist/ipcHandlers.js` | 820 | `localOnly` |

#### `extensions` — 1 channel

| channel | file | line | registration |
|---|---|---|---|
| `extensions:send-authorities` | `dist/ipcHandlers.js` | 458 | `ipcMain.handle` |

#### `ide` — 1 channel

| channel | file | line | registration |
|---|---|---|---|
| `ide:is-installed` | `dist/ipcHandlers.js` | 862 | `localOnly` |

#### `logs` — 1 channel

| channel | file | line | registration |
|---|---|---|---|
| `logs:electron` | `dist/ipcHandlers.js` | 445 | `localOnly` |

#### `mic` — 3 channels

| channel | file | line | registration |
|---|---|---|---|
| `mic:get-access-status` | `dist/ipcHandlers.js` | 369 | `ipcMain.handle` |
| `mic:open-system-preferences` | `dist/ipcHandlers.js` | 415 | `ipcMain.handle` |
| `mic:request-access` | `dist/ipcHandlers.js` | 379 | `localOnly` |

#### `notification` — 2 channels

| channel | file | line | registration |
|---|---|---|---|
| `notification:open-system-preferences` | `dist/ipcHandlers.js` | 315 | `ipcMain.handle` |
| `notification:send` | `dist/ipcHandlers.js` | 280 | `ipcMain.handle` |

#### `script-jail` — 3 channels

| channel | file | line | registration |
|---|---|---|---|
| `script-jail:abort` | `dist/ipcHandlers.js` | 1173 | `localOnly` |
| `script-jail:run` | `dist/ipcHandlers.js` | 1170 | `localOnly` |
| `script-jail:warm` | `dist/ipcHandlers.js` | 1176 | `localOnly` |

#### `shell` — 2 channels

| channel | file | line | registration |
|---|---|---|---|
| `shell:open-external` | `dist/ipcHandlers.js` | 685 | `ipcMain.handle` |
| `shell:reveal-in-file-picker` | `dist/ipcHandlers.js` | 698 | `localOnly` |

#### `ssh` — 13 channels

| channel | file | line | registration |
|---|---|---|---|
| `ssh:choose-config-file` | `dist/remote/sshBridge.js` | 100 | `ipcMain.handle` |
| `ssh:choose-config-file` | `dist/remote/sshBridge.js` | 101 | `localOnly` |
| `ssh:connect` | `dist/remote/sshBridge.js` | 104 | `ipcMain.handle` |
| `ssh:connect` | `dist/remote/sshBridge.js` | 105 | `localOnly` |
| `ssh:forget-recent-host` | `dist/remote/sshBridge.js` | 96 | `ipcMain.handle` |
| `ssh:forget-recent-host` | `dist/remote/sshBridge.js` | 97 | `localOnly` |
| `ssh:get-state` | `dist/remote/sshBridge.js` | 81 | `ipcMain.handle` |
| `ssh:get-state` | `dist/remote/sshBridge.js` | 84 | `localOnly` |
| `ssh:list-hosts` | `dist/remote/sshBridge.js` | 88 | `ipcMain.handle` |
| `ssh:list-hosts` | `dist/remote/sshBridge.js` | 89 | `localOnly` |
| `ssh:open-local-window` | `dist/remote/sshBridge.js` | 146 | `ipcMain.handle` |
| `ssh:stop-server` | `dist/remote/sshBridge.js` | 141 | `ipcMain.handle` |
| `ssh:take-intent` | `dist/remote/sshBridge.js` | 137 | `ipcMain.handle` |

#### `storage` — 3 channels

| channel | file | line | registration |
|---|---|---|---|
| `storage:get-items` | `dist/ipcHandlers.js` | 438 | `ipcMain.handle` |
| `storage:get-items-sync` | `dist/ipcHandlers.js` | 433 | `ipcMain.on` |
| `storage:update-items` | `dist/ipcHandlers.js` | 441 | `ipcMain.handle` |

#### `updater` — 4 channels

| channel | file | line | registration |
|---|---|---|---|
| `updater:apply` | `dist/ipcHandlers.js` | 272 | `localOnly` |
| `updater:check-for-updates` | `dist/ipcHandlers.js` | 681 | `localOnly` |
| `updater:get-state` | `dist/ipcHandlers.js` | 276 | `localOnly` |
| `updater:quit-and-install` | `dist/ipcHandlers.js` | 275 | `localOnly` |

#### `wcv` — 22 channels

| channel | file | line | registration |
|---|---|---|---|
| `wcv:acquire` | `dist/wcvIpcHandlers.js` | 426 | `registerHandle` |
| `wcv:capture-page` | `dist/wcvIpcHandlers.js` | 690 | `registerHandle` |
| `wcv:control` | `dist/wcvIpcHandlers.js` | 595 | `registerHandle` |
| `wcv:demote` | `dist/wcvIpcHandlers.js` | 556 | `registerHandle` |
| `wcv:dispose` | `dist/wcvIpcHandlers.js` | 693 | `registerHandle` |
| `wcv:elevate` | `dist/wcvIpcHandlers.js` | 548 | `registerHandle` |
| `wcv:find` | `dist/wcvIpcHandlers.js` | 560 | `registerHandle` |
| `wcv:focus-hub` | `dist/wcvIpcHandlers.js` | 577 | `registerHandle` |
| `wcv:hide` | `dist/wcvIpcHandlers.js` | 468 | `registerHandle` |
| `wcv:insert-text` | `dist/wcvIpcHandlers.js` | 671 | `registerHandle` |
| `wcv:navigate` | `dist/wcvIpcHandlers.js` | 589 | `registerHandle` |
| `wcv:send-key` | `dist/wcvIpcHandlers.js` | 665 | `registerHandle` |
| `wcv:send-mouse` | `dist/wcvIpcHandlers.js` | 659 | `registerHandle` |
| `wcv:set-agent-controlling` | `dist/wcvIpcHandlers.js` | 522 | `registerHandle` |
| `wcv:set-drag-over` | `dist/wcvIpcHandlers.js` | 552 | `registerHandle` |
| `wcv:set-overlay-active` | `dist/wcvIpcHandlers.js` | 540 | `registerHandle` |
| `wcv:set-pinned` | `dist/wcvIpcHandlers.js` | 518 | `registerHandle` |
| `wcv:set-portal-overlay-open` | `dist/wcvIpcHandlers.js` | 544 | `registerHandle` |
| `wcv:set-theme-color` | `dist/wcvIpcHandlers.js` | 507 | `registerHandle` |
| `wcv:set-viewport-size` | `dist/wcvIpcHandlers.js` | 677 | `registerHandle` |
| `wcv:show` | `dist/wcvIpcHandlers.js` | 444 | `registerHandle` |
| `wcv:stop-find` | `dist/wcvIpcHandlers.js` | 570 | `registerHandle` |

#### `webview` — 23 channels

| channel | file | line | registration |
|---|---|---|---|
| `webview:cancel-download` | `dist/ipcHandlers.js` | 778 | `localOnly` |
| `webview:clear-network-requests` | `dist/ipcHandlers.js` | 1021 | `localOnly` |
| `webview:download-image` | `dist/ipcHandlers.js` | 800 | `localOnly` |
| `webview:execute-js-frame-isolated-world` | `dist/ipcHandlers.js` | 1163 | `localOnly` |
| `webview:execute-js-isolated-world` | `dist/ipcHandlers.js` | 958 | `localOnly` |
| `webview:get-memory-usage` | `dist/ipcHandlers.js` | 873 | `localOnly` |
| `webview:get-network-requests` | `dist/ipcHandlers.js` | 1012 | `localOnly` |
| `webview:handle-file-chooser` | `dist/ipcHandlers.js` | 1137 | `localOnly` |
| `webview:handle-javascript-dialog` | `dist/ipcHandlers.js` | 1076 | `localOnly` |
| `webview:list-frames` | `dist/ipcHandlers.js` | 1162 | `localOnly` |
| `webview:open-download` | `dist/ipcHandlers.js` | 764 | `localOnly` |
| `webview:resolve-download` | `dist/ipcHandlers.js` | 785 | `localOnly` |
| `webview:resolve-upload-files` | `dist/ipcHandlers.js` | 1154 | `localOnly` |
| `webview:set-agent-controlled` | `dist/ipcHandlers.js` | 729 | `localOnly` |
| `webview:set-dialog-policy` | `dist/ipcHandlers.js` | 1051 | `localOnly` |
| `webview:set-download-dir` | `dist/ipcHandlers.js` | 707 | `localOnly` |
| `webview:set-file-chooser-policy` | `dist/ipcHandlers.js` | 1130 | `localOnly` |
| `webview:set-input-files` | `dist/ipcHandlers.js` | 1147 | `localOnly` |
| `webview:show-download-in-folder` | `dist/ipcHandlers.js` | 771 | `localOnly` |
| `webview:webmcp-call-tool` | `dist/ipcHandlers.js` | 1046 | `localOnly` |
| `webview:webmcp-cancel-tool-call` | `dist/ipcHandlers.js` | 1050 | `localOnly` |
| `webview:webmcp-list-tools` | `dist/ipcHandlers.js` | 1045 | `localOnly` |
| `webview:webmcp-set-enabled` | `dist/ipcHandlers.js` | 1038 | `localOnly` |

#### `window` — 12 channels

| channel | file | line | registration |
|---|---|---|---|
| `window:close` | `dist/ipcHandlers.js` | 532 | `ipcMain.handle` |
| `window:close-context-menu` | `dist/ipcHandlers.js` | 626 | `ipcMain.handle` |
| `window:is-maximized` | `dist/ipcHandlers.js` | 528 | `ipcMain.handle` |
| `window:maximize` | `dist/ipcHandlers.js` | 516 | `ipcMain.handle` |
| `window:minimize` | `dist/ipcHandlers.js` | 510 | `ipcMain.handle` |
| `window:reset-zoom` | `dist/ipcHandlers.js` | 647 | `ipcMain.handle` |
| `window:set-title-bar-overlay` | `dist/ipcHandlers.js` | 484 | `ipcMain.handle` |
| `window:show-context-menu` | `dist/ipcHandlers.js` | 586 | `ipcMain.handle` |
| `window:toggle-devtools` | `dist/ipcHandlers.js` | 538 | `ipcMain.handle` |
| `window:unmaximize` | `dist/ipcHandlers.js` | 522 | `ipcMain.handle` |
| `window:zoom-in` | `dist/ipcHandlers.js` | 645 | `ipcMain.handle` |
| `window:zoom-out` | `dist/ipcHandlers.js` | 646 | `ipcMain.handle` |

#### `wizard` — 1 channel

| channel | file | line | registration |
|---|---|---|---|
| `wizard:complete` | `dist/ideInstall/wizard.js` | 100 | `ipcMain.handle` |

#### `wsl` — 2 channels

| channel | file | line | registration |
|---|---|---|---|
| `wsl:connect` | `dist/ipcHandlers.js` | 949 | `localOnly` |
| `wsl:get-state` | `dist/ipcHandlers.js` | 931 | `localOnly` |

## Code areas by size

| Area | size | content |
|---|---|---|
| `dist/remote/` | 484 KB | SSH, transport, sign-in, config host |
| `dist/computerActuator/` | 424 KB | computer action execution |
| `dist/computer/` | 296 KB | permissions, preview, desktop helpers |
| `dist/desktopHost/` | 220 KB | desktop host |
| `dist/browserStream/` | 160 KB | browser capture and streaming |
| `dist/wcv*` | 260 KB | registry and z-order (browser control) |
| `dist/ideInstall/` | — | IDE installation |
| `dist/vendor/`, `dist/proto/` | 168 KB | third-party code and protobuf |

## Two projects at work, side by side

Tried on 2026-12-22 with two empty folders as projects and a `sleep` in the terminal of each, looking at
the process list after every step. Nothing was sent to a model, so the answers in chat were not compared.
Only behaviour is described here: no code is taken from it.

| What happens | Antigravity 2.39 | Kepler (`dev`) | Kepler is |
|---|---|---|---|
| Another project is chosen while a program runs | The program goes on | The program goes on | equal |
| Back to the first project | Its terminal is there, with its text | The same | equal |
| The window is reloaded | Terminal and program found again | The same | equal |
| A terminal with a program in it is closed | The tab goes without a question and the program was still alive seconds later | "Hide" leaves it running and reachable, "End" stops it | ahead |
| The app is closed and opened again | The programs go on alone; the terminal is not found again | The server is a separate process: closing the window changes nothing. When the server stops, programs end with it | ahead |
| Seeing from the sidebar where work goes on | A project with only a terminal at work is not in the sidebar | Each project shows working, waiting for you or idle, and the agents in line are listed | ahead |
| More than one terminal in a project | Tabs, with a button for a new one | The same, since this comparison | was behind |
| Knowing what runs in a terminal | The tab takes the name of the program | The same, since this comparison | was behind |
| The side panel when the project changes | Each project remembers whether it was open | The same for the terminal panel, since this comparison | was behind |

Not tried there: how many terminals it allows, and what it does with many agents together. Its method list
names one stream of updates for all the projects (`ProjectUpdatesStream`) and a list of background tasks
(`ListBackgroundTasks`); how they behave was not seen.

The three rows where Kepler was behind are acceptance points 11 to 13 of
[decision 0030](../decisions/0030-many-projects-at-once.md).

## Declared unknowns

- Static analysis coverage: **partial**. 38 sources that load Electron were not fully examined; 143 sources have unresolved semantics.
- Renderer → handler call coupling: **ambiguous for 149 out of 150 dispatches**, because multiple candidate handlers share the channel or identity is dynamic. I do not assert which handler serves which call.
- 31 IPC operations with dynamically expressed channel: value unknown.
- No execution: runtime reachability, actual protocol registration, and permissions are not proven. Parsing is inert.
- Analysis performed with `semantic_analysis: structure-only`: no semantic graph, 2,000 unretained semantic records declared unknown.
- The 50 source maps present belong only to `builder-util-runtime` in `node_modules`, not to app code.

## Where extraction lives

`~/.cache/rea-antigravity/out/` (24 MB). The original asar at `/opt/Antigravity/resources/app.asar` was not modified.
