# 0037: A backup counts only after it was restored

- **Status:** Accepted
- **Date:** 2026-12-23
- **Follows:** [0034](0034-kepler-host.md), [0035](0035-kepler-keys.md), and [#396](https://github.com/autcir/kepler/issues/396)

## Decision

1. **[restic](https://github.com/restic/restic) makes the copies**, encrypted before they leave the server. The
   store is on another machine, behind `rest-server --append-only`: the server adds and reads, and cannot delete.
2. **"Made" and "proven" are two words.** `scripts/server-backup.sh prove` restores the newest copy into an
   empty database and asks for the same number of rows in every table. The rows are counted in the same snapshot
   the dump is made from, so the number is exact. A new copy does not inherit the proof of the old one.
3. **Keys are left out of the copy.** The person keeps them apart: a copy that carries the key that opens it
   protects nothing.
4. **Old copies are removed only by the machine that keeps them**: 7 daily, 4 weekly, 6 monthly. The last proven
   copy always stays, and with none proven nothing is removed.
5. **`backup` is the third order of `kepler-host`.** It starts the unit written in the settings of the server and
   nothing else. On the computer of the person it asks for the password, like a restart.
6. **Restoring over live data is not a button.** It can delete data.

## Consequences

- The server needs `restic`, `jq`, the PostgreSQL client and room for one copy in clear while the work lasts.
- The proof runs on the same server, in a database that is dropped at the end. It does not prove that another
  machine could be started from the copy.
- A server that is taken over can read its own copies and write false reports. It cannot remove a copy. It could
  date false copies so that the keeper removes real ones, so the keeper checks that every new copy arrived when
  it says, and removes nothing when one did not. From that day on its new copies are worth nothing.
- A copy that restic could not finish is not marked as made: it is never restored as a proof, and goes after a day.
