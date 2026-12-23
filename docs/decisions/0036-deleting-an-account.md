# 0036: A deleted account leaves the work and no trace of the person

- **Status:** Accepted
- **Date:** 2026-12-23

## Context

A person could download what Kepler holds about them and could not delete it. Deleting the row of the user
was not enough: six columns must name an author and refuse, and the address is written as plain text in
plans, decisions, proposals and the audit log. The audit log is also a chain of hashes over the author, so
taking the author off breaks it.

## Decision

1. The person asks for it, with the address of the account, within ten minutes of signing in. The same rule
   serves a password and Google. An agent is refused, on the API and through the MCP server.
2. A workspace with nobody else in it is deleted. It waits while work is running there.
3. In a workspace with other people the shared work stays. The address and the id of the person are taken
   out of every text and document of it, the name out of every place that says who did something, and
   "Someone who left" stands there. A name inside a sentence somebody wrote stays, since it may be a
   common word.
4. The only owner of a workspace with other people is refused until there is another owner.
5. Rows of other workspaces are not touched. An address can be registered by somebody it does not belong
   to, and deleting that account must not change what others wrote.
6. Columns that must name an author name a new account that nobody can enter and that has no link to the
   old one.
7. The audit chain is checked, then computed again without the person, and an entry says so. It also says
   where the chain was already broken, if it was: writing it again must not hide that.
8. All of it is one transaction.

The columns are found in the catalogue of the database, by two functions of migration 0084, not in a list:
a table added later is covered. The test reads every column of the database for the address, the id and the
name.

## Consequences

- The migration only adds two functions. It changes no table and no row.
- A hash of the audit log noted elsewhere before a person left does not match after.
- Copies made with `scripts/backup-db.sh` keep the person until they are deleted. Restoring one brings the
  account back, and it has to be deleted again.
- Files on the disk are not touched: the folders of the projects belong to who runs the machine, and the
  history of Git keeps the authors of its commits.
