# Contributing to Kepler

Kepler is Rust-first and contract-driven. A change is complete when the API, the client and the
checks agree. English is the project language: code, comments, commits, documentation and issues.

## Before you start

- Open an issue for anything larger than a typo. Describe the user problem, not only the solution.
- For a new capability, write the API shape first: endpoint, request, response and error cases.
- Never commit secrets, tokens, `.env` files or private repository contents.

## Setup

```bash
cp .env.example .env
docker compose up -d db   # the password comes from POSTGRES_PASSWORD in .env
export DATABASE_URL=postgres://kepler:kepler@127.0.0.1:5433/kepler
make api     # terminal 1
make web     # terminal 2
```

The Command Center is on <http://localhost:3000>, the API on <http://127.0.0.1:8080>.

## Definition of done

Run the full gate before opening a pull request:

```bash
node scripts/check-repo.mjs
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm typecheck
pnpm build
make contract-check
```

`make gate` runs the same checks for what your branch changed and nothing else: it reads `.gate`, runs only the steps
whose paths changed against `origin/dev`, reports the steps it skipped, and fails a step that needs a variable you have not
set (the PostgreSQL tests need `KEPLER_TEST_DATABASE_URL`) instead of skipping it. `./scripts/gate.sh run --post` also
records the result as the `local-gate` commit status, and `./scripts/gate.sh merge <pr>` merges only when that status is
green for the exact head of the pull request.

For a UI change, exercise the flow in a real browser on desktop and mobile and attach screenshots.
For an API change, run `./scripts/smoke-api.sh` against a live server.

## Contract workflow

1. Change the Rust handler and its `#[utoipa::path]` annotation.
2. Run `make contract`.
3. Update the typed client in `desktop/src/renderer/src/command-center/apiClient.ts` to match. No invented fields.
4. Add or update the smoke coverage when the endpoint is part of a core flow.
5. Commit the handler, the contract and the client together.

CI fails when `contracts/openapi.json` does not match the handlers. Generated files are never
edited by hand.

## Code conventions

**Rust**

- `cargo fmt`, Clippy with warnings denied.
- Handlers return `Result<Json<T>, ApiError>`. No `unwrap()` on request data.
- Persist through a store; do not put SQL in handlers.
- Scope every query by organization or project.
- Migrations are forward-only. Once released, never edit one; add a new file.

**TypeScript and CSS**

- Strict TypeScript, no `any`, no non-null assertions on server data.
- Fetch through `desktop/src/renderer/src/command-center/apiClient.ts`; do not call `fetch` from components.
- Use the `--cc-*` tokens instead of literal colours or spacing.
- Every interactive control has an accessible name and a visible focus state.

## Commits and branches

Use a short conventional message:

```text
feat(ui): add the run board
fix(api): scope project lookup by organization
docs: record the session cookie decision
```

Work on `dev` in your own clone: one topic per commit, only the files you changed, `git pull --rebase` before you push. An outside contributor opens a pull request against `dev` from a fork. `main` only receives releases ([decision 0027](docs/decisions/0027-main-and-dev.md), [decision 0028](docs/decisions/0028-one-working-branch.md)).

The gate is the CI run plus a diff that someone read, not a person's name. This repository has one
maintainer account, so a pull request that nobody else can approve is merged by its author under
these conditions:

- the full gate above is green in CI;
- the diff was read line by line, and the pull request body carries a self-review note: what was
  checked, what was not, and what could still break;
- auth, payments, deploy and dependency changes wait for a second person: put the diff in an issue
  and do not merge until someone answers.
- a migration merges on the mechanical gate: the PostgreSQL 16 CI job applies every migration on an
  empty database, and the pull request carries a migration note. A destructive migration (a drop, a
  rewrite, a lossy type change) needs the owner's explicit yes. See
  `docs/decisions/0019-migrations-gate.md`.

When a second maintainer account exists, that account approves and merges. Nobody approves their own
pull request. See `docs/decisions/0014-one-maintainer-merge-rule.md`.

## Reporting a bug

Use the bug template. Include the exact error, the endpoint or screen, the commit and a minimal
reproduction. Remove tokens, emails and repository paths that are not yours.

Security issues go through [SECURITY.md](SECURITY.md), never a public issue.
