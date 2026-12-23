# Kepler agent instructions

Kepler is a workspace for engineering with coding agents: you describe a change, an orchestrator
writes orders, workers carry them out in their own git worktrees, a second model reviews, and the
result lands on a branch. It ends as Rust only ([decision 0022](docs/decisions/0022-rust-only.md)).

The owner's message wins over this file. This file wins over a skill, a document and a comment in the
code. When two of them disagree, follow the higher one and say so in the report.

Three ways to lose work or leak it:

- The repository is public: no credentials, personal data, host names, addresses, client names or
  internal notes in code, commits, pull requests or documents. Name a secret by its variable only.
- Never touch another agent's copy, and never push to `main`: it changes only by the release pull request. Work goes to `dev` from your own clone, with no branch of its own ([decision 0028](docs/decisions/0028-one-working-branch.md)).
- Never stop or restart a running instance, and never run a migration against one, without being
  asked. A migration follows [decision 0019](docs/decisions/0019-migrations-gate.md).

## Read before the first edit

- [ARCHITECTURE.md](ARCHITECTURE.md): the processes, the crates and the invariants.
- [GLOSSARY.md](GLOSSARY.md): the words used in code, reports and commits.
- [docs/audit/RUST-ONLY-PLAN.md](docs/audit/RUST-ONLY-PLAN.md): where the work is and what is next.
- [docs/decisions](docs/decisions/README.md): settled questions.
- [CONTRIBUTING.md](CONTRIBUTING.md): the bar for a change.

## Rules

- English everywhere. `node scripts/check-repo.mjs` fails on Italian text, on a real network address
  in a document and on a broken link.
- New endpoints are written in Rust. The Node server in `desktop/server.ts` only receives fixes, and a
  route that moves to Rust is deleted from Node in the same change.
- One clone of `dev` per agent, reused: commit only your files, `git pull --rebase`, push to `dev`. No work branch and no worktree.
- A test counts only if it fails without the change. Name it in the commit, `Red-first: <package> <test target> <test name>`, and CI tries it with the sources of the commit before (`scripts/red-first.sh`).
- A change to the interface is checked in a real browser, desktop and phone width, with no console
  errors.
- No new dependency or tool without the owner's approval.
- Heavy builds run one at a time: `CARGO_BUILD_JOBS=2`, and never build Electron beside them.

## Checks

```bash
node scripts/check-repo.mjs
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
make contract-check                      # contracts/openapi.json matches the handlers
cd desktop && pnpm typecheck && pnpm exec vitest run && pnpm build && node ../scripts/check-budgets.mjs
```

`make gate` runs these for what changed and records the result against the commit (`.gate`, `scripts/gate.sh`).

Tests that need PostgreSQL read `KEPLER_TEST_DATABASE_URL`; without it they are skipped, and a query
that was never run against a database is not verified.
