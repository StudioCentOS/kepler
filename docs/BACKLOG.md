# Backlog

Owner order of 21/12/2026: only `main` and `dev`, no open pull requests and no open issues. Issues are
closed with a link here; new work is added here, not as an issue.

| Issue | Opened | Title | Text |
|---|---|---|---|
| [#216](https://github.com/autcir/kepler/issues/216) | 2026-12-18 | Proposal: Kepler as the single workspace for all sessions (A-D delivery order) | [docs/proposals/single-workspace.md](proposals/single-workspace.md) |
| (none) | 2026-12-21 | Upgrade sqlx 0.8 to 0.9 | Clears the last Rust advisory in Cargo.lock: rsa 0.9.10 comes in through sqlx-mysql 0.8.6, which is never compiled; sqlx 0.9 uses rsa 0.10. It touches every query call and the migration runner, so it needs its own pull request and the PostgreSQL tests. Alert dismissed as not used meanwhile. |
| (none) | 2026-12-21 | Default branch against decision 0027 | The decision says `dev` is the default branch; GitHub reports `main`. Change the default or amend the decision. Dependabot scans the default branch only. |
| (none) | 2026-12-21 | Require a pull request on `main` and `dev` | Decision 0027 asks for it; the protection today requires the five checks and forbids deletion and force push, nothing more. Needs a second maintainer account or a written bypass. |
| (none) | 2026-12-21 | Real sign-in check on production | Google and GitHub sign-in with a real account, on the reqwest 0.13 binary. A fake token only proves the route answers 401. |
| (none) | 2026-12-21 | `npx` installer and macOS or Windows builds | `scripts/install.sh` covers Linux x86_64. A thin npm wrapper needs an npm account and the owner's approval; the release has no macOS or Windows build to install. |
| (none) | 2026-12-21 | Private continuous copy of unmerged local work | The hourly rescue job no longer pushes Kepler to the public repository. Work after 2026-12-21 is covered by nothing continuous. See [HANDOFF-2026-12-21.md](HANDOFF-2026-12-21.md). |
