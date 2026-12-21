# Backlog

Owner order of 21/12/2026: only `main` and `dev`, no open pull requests and no open issues. Issues are
closed with a link here; new work is added here, not as an issue.

| Issue | Opened | Title | Text |
|---|---|---|---|
| [#216](https://github.com/autcir/kepler/issues/216) | 2026-12-18 | Proposal: Kepler as the single workspace for all sessions (A-D delivery order) | [docs/proposals/single-workspace.md](proposals/single-workspace.md) |
| (none) | 2026-12-21 | Upgrade sqlx 0.8 to 0.9 | Clears the last Rust advisory in Cargo.lock: rsa 0.9.10 comes in through sqlx-mysql 0.8.6, which is never compiled; sqlx 0.9 uses rsa 0.10. It touches every query call and the migration runner, so it needs its own pull request and the PostgreSQL tests. Alert dismissed as not used meanwhile. |
