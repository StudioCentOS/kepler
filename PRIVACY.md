# Privacy and data

Kepler is software you run yourself. This page says what the software stores and sends. It is not a
statement about any hosted service; whoever operates one owes its users their own.

## What the control plane stores

In its PostgreSQL database, on the machine that runs it:

- Accounts: email address, an Argon2id password hash, role, organization membership.
- Sessions: a SHA-256 hash of each token, with creation and expiry times.
- Your work: projects, tasks, goals, runs, orders, reviews, notes, documents, conversations with the
  Orchestrator, schedules and automations.
- Provider keys and cloud credentials, sealed under the vault key. Without the key they cannot be read.
- An audit log of sign-ins and changes, hash-chained so tampering shows.
- Web Push subscriptions, when you turn notifications on.
- Billing records (customer and subscription identifiers from the payment provider) when billing is enabled.
  Card numbers never reach Kepler.

The desktop app also keeps a local profile on the user's computer (settings, local sessions and a SQLite file).

## What leaves the machine

- Prompts and project context go to the model provider you configure, under that provider's terms. Pick a
  provider whose retention terms you accept for your code.
- Requests go to the services you connect: GitHub, a payment provider, a push service, MCP servers you
  install.
- The desktop app checks the project's releases for updates and installs only a build whose attestation
  verifies.

Kepler does not include analytics, advertising or crash-reporting SDKs and sends no usage telemetry to its
authors.

## Retention and deletion

Data stays until an owner deletes it: a project, a conversation or a task can be deleted in the app, and
deleting a project removes its tasks, goals and runs. Backups made with `scripts/backup-db.sh` keep what the
database held at that time; delete old dumps on your own schedule.

A signed-in person can download their own data as one JSON document: `GET /api/v1/account/export`. It
leaves out password and token hashes and push keys.

There is no account-deletion endpoint yet. Several records point at the account without a delete rule, so
deleting a person needs a decision on what happens to shared project content. Until then an operator removes
a person's rows directly in the database. This is a known release gap.

## Reporting

Security problems: see [SECURITY.md](SECURITY.md).
