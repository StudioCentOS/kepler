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

## Your other servers

`scripts/server-backup.sh` copies the databases and files of a server, encrypted, to another machine, and proves
the copy by restoring it ([decision 0037](decisions/0037-server-backup.md)). It needs `restic`, `jq` and the
PostgreSQL client.

On the machine that keeps the copies, run `rest-server --append-only` with a password file and TLS, reachable
only by your servers. Once a day, with `RESTIC_REPOSITORY` set to the folder on its disk:

```bash
server-backup.sh prune
```

On the server, a private file such as `/etc/kepler-backup.env`:

```bash
RESTIC_REPOSITORY=rest:https://user:password@copies.example.com/shop/
RESTIC_PASSWORD_FILE=/etc/kepler-backup.password
BACKUP_DATABASES=shop
BACKUP_PATHS=/srv/shop/uploads:/etc/shop
BACKUP_KEYS=/etc/shop/vault.key
```

Keep the password file and every file of `BACKUP_KEYS` in another safe place: without them no copy opens. Two
units, `kepler-backup.service` with `server-backup.sh make` and `kepler-backup-proof.service` with
`server-backup.sh prove`, read that file with `EnvironmentFile=`. Use `Type=oneshot`, and give each a timer: every
day for the first, every week for the second.

To see it on the Cloud page and start a copy from there, add it to `/etc/kepler-host.json`:

```json
{
  "services": [],
  "backup": { "unit": "kepler-backup.service", "report": "/var/lib/kepler-backup/report.json" }
}
```

`prove` makes a database and drops it, so its PostgreSQL role needs `CREATEDB`. A backup that starts while a proof
runs waits for it.

The account of `kepler-host` must be allowed to read the report and to start that unit, and nothing more.
