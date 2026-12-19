# Backup and restore

Kepler keeps its state in one PostgreSQL database, plus one vault key. Both are needed: provider keys and cloud
credentials are sealed under the vault key, and a database restored without it holds secrets nobody can read.

## Back up

```bash
DATABASE_URL=postgres://... KEPLER_VAULT_KEY_FILE=/path/to/vault.key scripts/backup-db.sh /var/backups/kepler
```

It writes a `pg_dump` custom-format file and a copy of the key file, both mode `0600`, and lists the dump to
prove it can be read. Run it before every upgrade, because migrations only move forward and run when the server
starts, and on a schedule (a systemd timer or cron entry). Copy the files off the machine.

With `KEPLER_ENCRYPTION_KEY` in the environment instead of a key file, store that value in your secret manager
with the same retention as the dump.

## Restore

Restore into a new, empty database, check it, and only then point the server at it.

```bash
createdb kepler_restore
TARGET_DATABASE_URL=postgres://.../kepler_restore scripts/restore-db.sh /var/backups/kepler/kepler-<time>.dump
```

The script refuses a database that already has tables, restores with `--exit-on-error`, and compares the table
count with the dump and the applied migrations. Put the backed-up key file back at `KEPLER_VAULT_KEY_FILE`
before starting the server.

CI runs the same two scripts against a throwaway database on every change, so a backup that cannot be restored
fails the build.
