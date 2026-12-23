#!/usr/bin/env bash
# server-backup.sh against a throwaway PostgreSQL and an append-only store, all on this machine.
#
#   scripts/server-backup.test.sh      needs initdb, restic, rest-server and jq
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
PATH="$PATH:$(dirname "$(command -v initdb || ls -d /usr/lib/postgresql/*/bin/initdb 2>/dev/null | tail -1)")"
for tool in initdb pg_ctl restic rest-server jq; do command -v "$tool" >/dev/null || { echo "missing: $tool" >&2; exit 1; }; done
dir="$(mktemp -d)"
store=""
cleanup() {
  [ -z "$store" ] || kill "$store" 2>/dev/null || true
  pg_ctl -D "$dir/pg" -m immediate stop >/dev/null 2>&1 || true
  rm -rf "$dir"
}
trap cleanup EXIT
fail() { echo "FAILED: $*" >&2; exit 1; }
ok() { echo "ok: $*"; }

export PGHOST="$dir" PGUSER=tester PGDATABASE=postgres
initdb -D "$dir/pg" -U tester -A trust --no-sync >/dev/null
pg_ctl -D "$dir/pg" -w -o "-k $dir -c listen_addresses=" -l "$dir/pg.log" start >/dev/null
createdb shop
psql -Xq -d shop -c 'create table orders(id int primary key, note text); insert into orders select g, $$n$$ || g from generate_series(1,500) g; create schema extra; create table extra."Odd Name"(a int); insert into extra."Odd Name" values (1),(2)'
mkdir -p "$dir/files/uploads"
echo "a picture" >"$dir/files/uploads/one.txt"
echo "MASTER-KEY-TEXT" >"$dir/files/vault.key"
echo "a password for the test" >"$dir/password"

port=$((20000 + RANDOM % 20000))
rest-server --path "$dir/store" --no-auth --append-only --listen "127.0.0.1:$port" >"$dir/store.log" 2>&1 &
store=$!
export RESTIC_PASSWORD_FILE="$dir/password" RESTIC_CACHE_DIR="$dir/cache" BACKUP_STATE="$dir/state"
export RESTIC_REPOSITORY="rest:http://127.0.0.1:$port/"
for _ in $(seq 50); do restic init >/dev/null 2>&1 && break; sleep 0.1; done
export BACKUP_DATABASES=shop BACKUP_PATHS="$dir/files" BACKUP_KEYS="$dir/files/vault.key"
run() { "$here/server-backup.sh" "$@"; }
field() { jq -r "$1" "$dir/state/report.json"; }

run make 2>/dev/null
[ "$(field .proven_at)" = null ] || fail "a copy nobody restored is called proven"
[ "$(field .problem)" = null ] || fail "a good copy has a problem"
run prove
first="$(field .proven_copy)"
[ "$first" = "$(field .copy)" ] || fail "the proof names another copy"
ok "a copy is made, restored, and every row is there"

inside="$(restic ls --tag kepler-copy latest)"
[[ "$inside" == *uploads/one.txt* ]] || fail "the uploaded file is missing"
[[ "$inside" != *vault.key* ]] || fail "the key travels with the data it opens"
if grep -rqa "MASTER-KEY-TEXT\|a picture" "$dir/store"; then fail "the store can be read"; fi
ok "files are in, the key is out, the store is unreadable"

[ -z "$(psql -XAt -c "select datname from pg_database where datname like 'kepler_proof%'")" ] || fail "a proof database stayed"
[ ! -e "$dir/state/work" ] || fail "the clear text of a copy stayed on the disk"
[ "$(stat -c %a "$dir/state" "$dir/state/report.json" | tr "\n" " ")" = "755 644 " ] || fail "kepler-host cannot read the report"
ok "nothing is left behind"

sleep 1
psql -Xq -d shop -c 'insert into orders values (501, $$x$$)'
run make 2>/dev/null
[ "$(field .copy)" != "$first" ] || fail "no new copy"
[ "$(field .proven_copy)" = "$first" ] || fail "a new copy inherits the proof of the old one"
ok "a new copy does not inherit the proof"

restic forget --tag kepler-copy --group-by "" --keep-last 1 >/dev/null 2>&1 || true
[ "$(restic snapshots --json --tag kepler-copy | jq length)" = 2 ] || fail "the server deleted a copy"
ok "the server cannot delete a copy"

# A copy whose rows are not those that were counted.
cat >"$dir/pg_restore" <<'S'
#!/bin/sh
"$REAL_PG_RESTORE" "$@" || exit 1
for word in "$@"; do case "$word" in --dbname=*) psql -Xq -d "${word#--dbname=}" -c 'delete from orders where id = 7' ;; esac; done
S
chmod +x "$dir/pg_restore"
if REAL_PG_RESTORE="$(command -v pg_restore)" PATH="$dir:$PATH" run prove >/dev/null 2>&1; then fail "one missing row was accepted"; fi
[ "$(field .problem.step)" = prove ] || fail "the failed proof is not in the report"
[ "$(field .proven_copy)" = "$first" ] || fail "a failed proof counts as one"
[ -z "$(psql -XAt -c "select datname from pg_database where datname like 'kepler_proof%'")" ] || fail "a failed proof left its database"
ok "one missing row is a failed proof"

sleep 1
run make 2>/dev/null
[ "$(restic snapshots --json --tag kepler-copy | jq length)" = 3 ] || fail "three copies were made"
# The machine that keeps the copies reads its own disk.
kill "$store"; wait "$store" 2>/dev/null || true; store=""
export RESTIC_REPOSITORY="$dir/store"
BACKUP_STATE="$dir/keeper" run prune
[ "$(restic snapshots --json --tag kepler-copy | jq length)" = 2 ] || fail "of three copies of one day, the newest and the proven one stay"
restic snapshots --json --tag "copy-$first" | jq -e 'length == 1' >/dev/null || fail "the proven copy was removed"
restic check --quiet --read-data >/dev/null || fail "the store is damaged"
ok "old copies go, the proven one stays"

RESTIC_REPOSITORY="$dir/empty" restic init >/dev/null
if RESTIC_REPOSITORY="$dir/empty" BACKUP_STATE="$dir/keeper" run prune >/dev/null 2>&1; then fail "copies were removed with none proven"; fi
ok "without a proof nothing is removed"

if BACKUP_DATABASES=missing run make >/dev/null 2>&1; then fail "a missing database was copied"; fi
[ "$(field .problem.step)" = make ] || fail "a failed copy is not in the report"
ok "a failed copy says so"
