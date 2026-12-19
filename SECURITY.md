# Security policy

## Supported versions

Kepler is pre-1.0. Security fixes land on `main` and are included in the next tagged release.
Only the latest release line is supported.

## Reporting a vulnerability

Use GitHub private vulnerability reporting:

<https://github.com/StudioCentOS/kepler/security/advisories/new>

Do not open a public issue, and do not include tokens, personal data or private repository
contents in a report. You will get an acknowledgement, a severity assessment and a remediation
plan. Please allow time for a fix before disclosure.

## Threat model

Kepler is designed to run on a machine or private network controlled by its operator.

Trusted:

- The operator and the local machine.
- The PostgreSQL instance and its credentials.
- The Rust control plane process.

Untrusted:

- Browser input and API payloads.
- Repository content, agent output and tool output.
- External integrations such as GitHub or MCP servers.

Out of scope for the day-zero release:

- Hosting Kepler as a public multi-tenant service.
- Running untrusted agent code in the browser.
- Protecting a machine that is already compromised.

## Current controls

- Argon2id password hashing.
- Random 256-bit session tokens, stored as SHA-256 hashes.
- Browser sessions in an HttpOnly, `SameSite=Strict`, `__Host-` cookie over HTTPS, with a CSRF check (a custom
  request header plus `Sec-Fetch-Site` or an Origin match). The web client keeps no token in storage; API clients
  use bearer tokens. See `docs/decisions/0003-session-transport.md`.
- Authentication on every product endpoint.
- Failed sign-ins are counted per account and per address and refused after a limit; every sign-in outcome is
  written to a hash-chained audit log.
- The server refuses to start without a vault key (`KEPLER_ENCRYPTION_KEY` or `KEPLER_VAULT_KEY_FILE`), so sealed
  provider keys and cloud credentials survive a restart.
- `X-Content-Type-Options`, `Referrer-Policy` and `Cross-Origin-Opener-Policy` on every response, and HSTS when
  the request came in over HTTPS.
- Organization-scoped project and run access checks.
- Role checks for project creation and membership management.
- Typed request bodies and one JSON error shape.
- CORS allowlist through `KEPLER_CORS_ORIGIN`.
- SQLx parameterised queries; no string-built SQL with user input.
- Docker services published on `127.0.0.1` by default.

## Known limitations

- Rate limiting covers sign-in only. Other routes, expensive agent routes and webhooks are not limited by the
  server; put a limit at the proxy.
- The failed-sign-in counters live in memory, so they reset when the server restarts.
- The web client has no Content-Security-Policy yet, only `frame-ancestors`. The desktop app does ship one.
- Plugins and MCP servers from the Market are configuration. An MCP command runs on the server host when an
  owner or admin probes it, with the server's privileges. Only install what you trust. See
  `docs/audit/MARKET-AUDIT-2026-12-19.md`.
- The control plane trusts the operator's network for database access.

## Operator guidance

- Change `POSTGRES_PASSWORD` and keep `.env` out of version control.
- Put Kepler behind TLS when it is reachable beyond localhost.
- Set `KEPLER_CORS_ORIGIN` to the exact web origin; do not use `*`.
- The container image runs as a non-root user. Keep the database port closed to the network.
- Back up the database before every upgrade and test the restore: `scripts/backup-db.sh` and `scripts/restore-db.sh`
  (see `docs/backup.md`). Migrations only move forward and run when the server starts.
- Keep the vault key (`KEPLER_VAULT_KEY_FILE`, the `kepler_state` volume) in the same backup plan as the database:
  secrets sealed under a lost key cannot be read.
- Probe readiness at `/ready`, which checks the database, not only `/health`.
- Rotate any token that may have appeared in a log or screenshot.
