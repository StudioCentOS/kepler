<p align="center">
  <img src="brand/kepler-app-icon.svg" alt="" width="112" height="112">
</p>

<h1 align="center">Kepler</h1>

<p align="center">
  A workspace for engineering with coding agents: orders, isolated worktrees, a second model that reviews.
</p>

<p align="center">
  <a href="https://github.com/autcir/kepler/releases/latest"><b>Releases</b></a>
  &nbsp;·&nbsp;
  <a href="#how-it-works">How it works</a>
  &nbsp;·&nbsp;
  <a href="#measurements">Measurements</a>
  &nbsp;·&nbsp;
  <a href="#run-it">Run it</a>
  &nbsp;·&nbsp;
  <a href="#documentation">Documentation</a>
</p>

![The Kepler home: a project, one box to type in, and four ways to start](docs/assets/home.webp)

## A change, from request to review

![A request typed in the chat becomes an order, a worker takes it, and the Live view shows it](docs/assets/tour.gif)

## How it works

1. You describe a change in the chat of a project. The orchestrator asks when the request is ambiguous.
2. It writes **orders**: one goal, numbered steps, the only files a worker may touch, the checks that
   prove it. An order that leaves a choice open is refused.
3. Each order runs in a coding CLI inside its own git worktree.
4. A verify command must pass, then a second model reviews the diff.
5. The result stays on a branch, and nothing is ever merged into `main`. The work of a project's lead that
   passes both is saved and pushed on the working branch you gave the project, `dev` until you write another.
   The card on the board follows the run.

Routines start the same path on a clock or when a card changes, with a daily limit. The words used
here are defined in the [glossary](GLOSSARY.md).

## Status

Kepler is in beta and moving to **Rust only**: one process, one database, the interface in Rust
([decision 0022](docs/decisions/0022-rust-only.md), [backlog](docs/audit/RUST-ONLY-PLAN.md)). Today one
Rust process holds the domain and serves the interface, which is still React.

| Part | Path | What it is |
|---|---|---|
| Control plane | `crates/control-plane` | Axum + SQLx on PostgreSQL 16: auth, projects, orchestration, dispatch, review, automations, OpenAPI |
| Agent runtime | `crates/agent-*`, `crates/runner`, `crates/swarm-*`, `crates/terminal-engine` | CLI discovery, adapters, Herdr panes, worktrees, PTY sessions |
| Engines | `crates/knowledge-engine`, `crates/skills-engine`, `crates/research-engine` | Code graph, skills with provenance, experiments |
| On a server | `crates/host` | `kepler-host`: what a server says about itself, and the few orders an SSH key of Kepler may give it |
| Command Center | `desktop/` | The React interface and the Electron shell |
| CLI | `apps/cli` | `kepler agents discover`, `kepler agents run`, and a client for a running control plane ([docs/agent-cli.md](docs/agent-cli.md)) |

## Measurements

| Process | Ready | Memory after 2 s |
|---|---|---|
| `kepler-api`, release build, 18 MiB binary | 0.02 s | 16 MiB |

Median of 5 runs on an i7-13700HX with 31 GB under Linux, on 2026-12-14, with an empty database and without
serving the interface. `node scripts/bench.mjs` measures it again.

The web build is held to a size budget in CI ([bench/budgets.json](bench/budgets.json), gzip): 898
KiB of JavaScript over all chunks, 310 of them before the first screen, and 74 KiB of CSS today. The build
leaves a compressed copy beside each file, and the server sends that one.

## Install

**Arch Linux and Omarchy.** Download `kepler-<version>-1-x86_64.pkg.tar.zst` from the
[latest release](https://github.com/autcir/kepler/releases/latest) (releases after 0.6.0 carry it) and install it:

```bash
sudo pacman -U kepler-*-x86_64.pkg.tar.zst
```

It adds Kepler to the menu and the `kepler-desktop` command. Without a package, the AppImage below runs on Arch
too: it needs `fuse2`, `alsa-lib` and `mesa`.

**Any Linux x86_64**, with one command and no sudo:

```bash
curl -fsSL https://raw.githubusercontent.com/autcir/kepler/main/scripts/install.sh | sh
```

[`scripts/install.sh`](scripts/install.sh) downloads the AppImage of the latest release (or the one in
`KEPLER_VERSION`), checks it against the release's `SHA256SUMS`, and puts it in `~/.local/opt/kepler` with a
`kepler-desktop` command in `~/.local/bin`. Nothing is written when the checksum differs.
`sh scripts/install.test.sh` tests it against a fake release. Debian and Ubuntu can use the `.deb` of the release.

The app opens on a control plane: name its address in `~/.config/KEPLER/control-plane.env`, as
`KEPLER_CONTROL_PLANE_URL=https://kepler.example.com`, or in the environment.

## Run it

You need a stable Rust toolchain, Node.js 22 or newer with pnpm 12.26 (the lockfile is written by pnpm 12), and Docker for PostgreSQL 16.

```bash
# 1. Database, reachable only from this computer. The password is in .env
cp .env.example .env
make db

# 2. The interface, once
(cd desktop && pnpm install && pnpm build)

# 3. Kepler (http://127.0.0.1:8080)
KEPLER_HOST=127.0.0.1 KEPLER_WEB_DIR="$PWD/desktop/out/web" \
DATABASE_URL="postgres://kepler:kepler@127.0.0.1:5433/kepler" make api
```

The first visit creates the owner account. Registration closes itself once an owner exists:
`POST /api/v1/auth/register` then answers 403, and the clients hide their sign-up form. Set
`KEPLER_ALLOW_SIGNUP=true` on a server that should let people create additional organizations, or
`KEPLER_ALLOW_SIGNUP=false` to keep registration closed even before the first owner is claimed.

The browser keeps its session in an `HttpOnly` `SameSite=Strict` cookie, so a reload does not sign
you out. Behind an HTTPS proxy the cookie gets `Secure` from `X-Forwarded-Proto`; set
`KEPLER_COOKIE_SECURE=true` when the proxy does not send it. See decision 0003.

For GitHub reads, Kepler can use a read-only GitHub App instead of a personal token. Set
`KEPLER_GITHUB_APP_ID`, `KEPLER_GITHUB_APP_INSTALLATION_ID` and either
`KEPLER_GITHUB_APP_PRIVATE_KEY` (base64url PKCS8 RSA) or `KEPLER_GITHUB_APP_PRIVATE_KEY_FILE`;
set `KEPLER_GITHUB_APP_WEBHOOK_SECRET` (or `GITHUB_WEBHOOK_SECRET`) for signed webhooks. The app
requests only read permissions (`actions`, `checks`, `contents`, `issues`, `metadata`,
`pull_requests`), caches the installation token until shortly before expiry, and exposes its
non-secret status at `GET /api/v1/github/app`. Repository sync uses the app token when configured
and falls back to `KEPLER_GITHUB_TOKEN`; outbound replies still use the configured write credential.

Google sign-in is opt-in: set `KEPLER_ALLOWED_EMAILS` (comma-separated addresses) and a Firebase
web app (`KEPLER_GOOGLE_PROJECT_ID`, public `KEPLER_GOOGLE_API_KEY`, optionally
`KEPLER_GOOGLE_AUTH_DOMAIN`) or a plain Google OAuth client id (`KEPLER_GOOGLE_CLIENT_ID`).
`GET /api/v1/auth/google/config` serves the public web configuration; `POST /api/v1/auth/google`
verifies the ID token (RS256 against Google's cached JWKS, issuer, audience, expiry and
`email_verified`) and creates a session only for an allowlisted address or an existing user. With the
allowlist empty both routes answer 404 and email/password keeps working. The browser loads the
Firebase SDK only when the Google button is pressed. The deployment's nginx policy allows `gstatic`,
`identitytoolkit`, `securetoken` and the Firebase auth frame.

GitHub sign-in uses an OAuth App: set `KEPLER_GITHUB_CLIENT_ID` and `KEPLER_GITHUB_CLIENT_SECRET` (or the `OIDC_GITHUB_*` aliases), with
callback URL `https://<host>/api/v1/auth/oidc/callback/github`. The browser goes through
`GET /api/v1/auth/oidc/login/github`; the callback reads the verified primary email from GitHub, applies
the same allowlist/existing-user rule and returns a one-time code that
`POST /api/v1/auth/oidc/exchange` turns into a session. The desktop app opens the central web login in
the system browser and receives the session on a one-shot loopback listener.

Failed sign-ins are limited: eight wrong passwords for one account, or thirty failures from one
address, in fifteen minutes answer `429` with `Retry-After`, and every sign-in lands in the audit log
(`GET /api/v1/audit-logs`). Behind a reverse proxy set `KEPLER_TRUST_PROXY=true` so the address is the
last `X-Forwarded-For` entry, and let the API be reached only through that proxy, or the header can be
forged. Without the setting, a private peer that sends forwarding headers is treated as an unknown
proxy and only the per-account limit applies.

The orchestrator talks to one OpenAI-compatible endpoint. Set `KEPLER_MODEL_BASE_URL` and
`KEPLER_MODEL` for the control plane, plus `KEPLER_MODEL_API_KEY` when the provider needs one. Without
the first two, sending a message answers 501: nothing is invented.

When the Orchestrator answers with Claude and the project has a git folder on the machine that runs
the control plane, it may read that folder, and only it, with Read, Glob and Grep. It cannot write or run
anything, and keys, `.env` files and the `.git` folder stay refused. A folder with fewer than three path
parts, or whose `.git` is a link, is never offered. The server must allow host workspaces
(`KEPLER_ALLOW_HOST_WORKSPACE=true` or a loopback bind). Set `KEPLER_WORKSPACE_ROOTS` to a list of
folders, separated like `PATH`, to offer nothing outside them. Pictures attached to a message reach
Claude as pictures; the other models are told they cannot see them.

The skills and the prompts you keep as files show in the Brain, under Library, when
`KEPLER_LIBRARY_DIR` names their folder (for example `~/.agents`, with `skills/NAME/SKILL.md` and
`prompts/`). Only the owner of the server opens them ([decision 0041](docs/decisions/0041-the-library-is-files.md)).

The Orchestrator can work by the rules you already keep for your agents. `KEPLER_OWNER_RULES` lists the files,
separated like `PATH`, and `KEPLER_OWNER_DECISIONS` names a program that gets each sentence of the request as
its last argument and prints what you decided about it before. Both are read at every message, only when the
person who set the server up writes from the page or the app, nobody else is in their organization, and Claude answers
([decision 0043](docs/decisions/0043-the-owner-s-rules-stay-in-their-files.md)).

The Agents page lists who is working, who waits for you and what is finished. `KEPLER_TERMINALS` names the program
that keeps your terminals (`hc`): the agents in them are on the same page, with their screens, for you alone.
`scripts/start-local.sh` runs two services, `api` and `ui`, each with its own settings: the page is served by `ui`, so set it there.
With
`KEPLER_TERMINALS_WRITE=on` you can also write to one, except when it asks something. Set it only on your own computer, never on a server
([decision 0044](docs/decisions/0044-one-page-for-every-agent.md)).

`KEPLER_HISTORY` names a folder of yours where Kepler keeps what your agents wrote to each other, and History on the same
page shows it with a scorecard for each agent. Write `settings.json` there first, and close the folder with `chmod 700`:

```json
{
  "machine": "desk",
  "machines": [{ "name": "server", "ssh": "server" }],
  "policy": { "text": ["~/code"], "private": ["clinic"], "privateWords": [], "signatures": [] },
  "leads": ["desk/t1"]
}
```

Only the folders under `text` keep words; every other session gives numbers alone. Another machine needs the `kepler`
command too ([decision 0051](docs/decisions/0051-a-history-of-the-agents.md)).

`KEPLER_BRAIN_BESIDE`, as `name=program`, lets the Brain page ask a Brain that lives elsewhere. Its notes are shown under
yours and never copied ([decision 0045](docs/decisions/0045-a-brain-beside-is-asked.md)).

A product that finds faults in itself can hand them to Kepler. On the page of the project, under *Defects found by the
product*, write its address and the name of the variable that holds its key: the name starts with `KEPLER_DEFECTS_KEY`,
and the value stays where Kepler runs. The four calls the product answers are in
[decision 0046](docs/decisions/0046-a-defect-of-a-product-becomes-an-order.md).

To change the interface, `make web` serves it at http://127.0.0.1:3000 and reloads it as you write; it asks
the control plane at `KEPLER_CONTROL_PLANE_URL`, `http://127.0.0.1:8080` when it is not set. The Electron app builds with `cd desktop && pnpm build:linux`.

### Push notifications

Kepler sends Web Push notifications from the control plane with its own VAPID key; no third-party
messaging SDK is involved. The private key stays out of the repository and out of the database:

- set `KEPLER_VAPID_PRIVATE_KEY` (base64url PKCS8 P-256) and optionally `KEPLER_VAPID_PUBLIC_KEY`
  and `KEPLER_VAPID_SUBJECT` (`mailto:` or `https://`), or
- set `KEPLER_VAPID_KEY_FILE=/path/to/vapid.key`: the control plane creates the file with mode `0600`
  on first start and loads it afterwards.

Generate the key when installing an instance and store it with the other deployment secrets. The
public key is served by `GET /api/v1/push/config`. On iPhone and iPad, Web Push requires iOS 16.4 or
later and the app added to the Home Screen; open Settings, Notifications to turn a device on, send
a test, turn devices off and choose which events (run finished, run failed, decision waiting,
routine daily limit) notify you. A push payload carries only a notification id and a fixed short
title; details stay in Kepler and no repository content is sent.

### Running it for real

- A vault key is required: set `KEPLER_ENCRYPTION_KEY` or `KEPLER_VAULT_KEY_FILE`. The server refuses to
  start without one, because provider keys and cloud credentials are sealed under it
  (`KEPLER_ALLOW_EPHEMERAL_VAULT=1` is for throwaway instances; `make api` sets it).
- Probe `GET /ready` (it checks the database), not only `/health`.
- Back up the database and the key together, and test the restore: [docs/backup.md](docs/backup.md).
- The container image runs as a non-root user; `docker-compose.yml` needs `POSTGRES_PASSWORD`.
- What is stored and what leaves the machine: [PRIVACY.md](PRIVACY.md). Hardening and known limits:
  [SECURITY.md](SECURITY.md).

## Checks

```bash
node scripts/check-repo.mjs     # English only, no real addresses in documents, no broken links
make check                      # fmt, clippy with warnings denied, tests, Command Center build, API contract
cd desktop && pnpm typecheck && pnpm exec vitest run && pnpm build && node ../scripts/check-budgets.mjs
```

`./scripts/verify-m3.sh` and `./scripts/verify-k12-k20.sh` run end to end on a clean PostgreSQL 16.
CI runs on GitHub-hosted runners and never executes a pull request coming from a fork.

A session that needs PostgreSQL for tests starts its own named, owned database and removes it when
the task ends (`scripts/test-db.owner` declares the owner and labels):

```bash
eval "$(./scripts/test-db.sh start my-session)"   # exports DATABASE_URL and KEPLER_TEST_DATABASE_URL
./scripts/test-db.sh stop my-session              # removes the container and its owner file
./scripts/test-db.sh cleanup                      # removes only containers owned by your user
```

## Documentation

| Read | For |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | Processes, crates, data flow, invariants |
| [GLOSSARY.md](GLOSSARY.md) | The words used in code and reports |
| [CONTRIBUTING.md](CONTRIBUTING.md) | The bar for a change |
| [AGENTS.md](AGENTS.md) | Rules for coding agents working on this repository |
| [docs/decisions](docs/decisions/README.md) | Settled questions |
| [docs/many-agents.md](docs/many-agents.md) | Ten rules for more than one agent, and what holds each of them |
| [docs/teamswarm.md](docs/teamswarm.md) | Letting TeamSwarm choose the free model of an order |
| [docs/provider-registry.md](docs/provider-registry.md) | External API provider manifest, commercial-use guard and periodic terms check |
| [docs/osv-scanning.md](docs/osv-scanning.md) | The OSV vulnerability gate for Cargo.lock and pnpm-lock.yaml |
| [CHANGELOG.md](CHANGELOG.md) | What changed in each version |
| [docs/releasing.md](docs/releasing.md) | Cutting a release, upgrading and rolling back |
| [docs/backup.md](docs/backup.md) | Backing up and restoring the database and the vault key |
| [PRIVACY.md](PRIVACY.md) | What Kepler stores and sends |
| [ROADMAP.md](ROADMAP.md) | Milestones |
| [SECURITY.md](SECURITY.md) | Reporting a vulnerability |
| [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) | Open-source attributions |

## License

[Apache License 2.0](LICENSE).
