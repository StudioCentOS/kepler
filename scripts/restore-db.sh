#!/usr/bin/env bash
# Restores a dump made by backup-db.sh into an EMPTY database and checks that the restore is complete.
#
#   TARGET_DATABASE_URL=postgres://.../kepler_restore scripts/restore-db.sh kepler-<time>.dump
#
# It refuses a database that already has tables: restoring over a live one mixes two histories. Create a fresh
# database, restore, check, then point the server at it. The check compares the number of tables and of applied
# migrations with the dump's own table of contents.
set -euo pipefail

dump="${1:?Usage: restore-db.sh DUMP_FILE}"
: "${TARGET_DATABASE_URL:?Set TARGET_DATABASE_URL to an empty database}"
test -s "$dump"

existing="$(psql "$TARGET_DATABASE_URL" -Atc "select count(*) from information_schema.tables where table_schema = 'public'")"
if [[ "$existing" != "0" ]]; then
  echo "refusing: the target already has $existing tables" >&2
  exit 1
fi

pg_restore --no-owner --exit-on-error --dbname="$TARGET_DATABASE_URL" "$dump"

expected="$(pg_restore --list "$dump" | grep -c ' TABLE public ' || true)"
restored="$(psql "$TARGET_DATABASE_URL" -Atc "select count(*) from information_schema.tables where table_schema = 'public' and table_type = 'BASE TABLE'")"
migrations="$(psql "$TARGET_DATABASE_URL" -Atc "select count(*) from _sqlx_migrations where success")"
echo "tables: $restored (dump lists $expected), migrations applied: $migrations"
if [[ "$restored" != "$expected" || "$migrations" == "0" ]]; then
  echo "the restore is incomplete" >&2
  exit 1
fi
echo "restore verified"
