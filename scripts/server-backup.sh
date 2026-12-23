#!/usr/bin/env bash
# Copies of a server that are encrypted before they leave it, and the proof that they can be restored.
#
#   server-backup.sh make     on the server: databases, files and settings into one new copy
#   server-backup.sh prove    on the server: restores the newest copy into an empty place and counts every row
#   server-backup.sh prune    on the machine that KEEPS the copies: 7 daily, 4 weekly, 6 monthly
#
# Settings come from the environment (docs/backup.md has the units and an example):
#   RESTIC_REPOSITORY, RESTIC_PASSWORD_FILE   where the copies go and what opens them
#   BACKUP_DATABASES   PostgreSQL databases by name, separated by spaces (PGHOST, PGUSER... as usual)
#   BACKUP_PATHS       files and folders, absolute, separated by colons
#   BACKUP_KEYS        key files, separated by colons: left OUT of the copy, and named so a person keeps them apart
#   BACKUP_STATE       a private folder for the work and the report (default /var/lib/kepler-backup)
#
# The server can add a copy and read it. It cannot delete one when the store is append-only.
set -euo pipefail
umask 077

action="${1:-}"
state="${BACKUP_STATE:-/var/lib/kepler-backup}"
report="$state/report.json"
work="$state/work"
proof_db=""

die() { echo "server-backup: $*" >&2; exit 1; }
now() { date -u +%Y-%m-%dT%H:%M:%SZ; }
command -v restic >/dev/null || die "restic is missing"
command -v jq >/dev/null || die "jq is missing"
: "${RESTIC_REPOSITORY:?Set RESTIC_REPOSITORY}" "${RESTIC_PASSWORD_FILE:?Set RESTIC_PASSWORD_FILE}"
# Others may read the report in it. The work beside it is closed by the umask.
[ -d "$state" ] || mkdir -p -m 755 "$state"

# Other fields of the report stay as they are: a new copy does not erase the date of the last proof.
write_report() {
  local old='{}'
  [ -s "$report" ] && old="$(jq -c . "$report" 2>/dev/null || echo '{}')"
  jq -c "$@" <<<"$old" >"$report.new"
  chmod 644 "$report.new"
  mv "$report.new" "$report"
}

finish() {
  local code=$?
  trap - EXIT
  [ -z "$proof_db" ] || dropdb --if-exists "$proof_db" || true
  rm -rf "$work"
  # The report says only which step failed: the text of a tool can hold an address or a name.
  if [ "$code" != 0 ] && [ "$action" != prune ]; then
    write_report --arg step "$action" --arg at "$(now)" '.problem = {step: $step, at: $at}'
  fi
  exit "$code"
}

# `schema.table count` for every ordinary table, in one order.
count_rows="select format('select %L, count(*) from %I.%I', n.nspname || '.' || c.relname, n.nspname, c.relname)
  from pg_class c join pg_namespace n on n.oid = c.relnamespace
  where c.relkind = 'r' and n.nspname !~ '^pg_' and n.nspname <> 'information_schema' order by 1"

make_copy() {
  local stamp db snapshot
  stamp="$(date -u +%Y%m%dT%H%M%SZ)"
  mkdir -p "$work/copy"
  printf '%s\n' "$stamp" >"$work/copy/stamp"
  for db in ${BACKUP_DATABASES:-}; do
    [[ "$db" =~ ^[A-Za-z0-9_][A-Za-z0-9_-]*$ ]] || die "a database has a name that is not plain"
    # The rows are counted in the very snapshot the dump is made from, so the proof can ask for the same number.
    coproc SESSION { psql -XqAt -F ' ' -v ON_ERROR_STOP=1 -d "$db"; }
    # shellcheck disable=SC2153
    local in="${SESSION[1]}" out="${SESSION[0]}" pid="$SESSION_PID" line
    echo "begin isolation level repeatable read read only; select pg_export_snapshot();" >&"$in"
    read -r snapshot <&"$out" || die "the database did not answer"
    pg_dump --format=custom --no-owner --snapshot="$snapshot" --file="$work/copy/$db.dump" "$db"
    printf '%s\n\\gexec\n\\echo end-of-counts\n' "$count_rows" >&"$in"
    : >"$work/copy/$db.rows"
    while read -r line <&"$out" && [ "$line" != end-of-counts ]; do echo "$line" >>"$work/copy/$db.rows"; done
    [ "${line:-}" = end-of-counts ] || die "the rows could not be counted"
    echo '\q' >&"$in"
    wait "$pid"
    pg_restore --list "$work/copy/$db.dump" >/dev/null
  done

  local what=("$work/copy") leave_out=() one
  local -a paths=() keys=()
  IFS=: read -ra paths <<<"${BACKUP_PATHS:-}"
  IFS=: read -ra keys <<<"${BACKUP_KEYS:-}"
  for one in "${paths[@]}"; do
    [[ "$one" = /* ]] && [ -e "$one" ] || die "a path of BACKUP_PATHS is not there"
    what+=("$one")
  done
  for one in "${keys[@]}"; do leave_out+=(--exclude "$one"); done
  [ -n "${BACKUP_DATABASES:-}" ] || [ "${#paths[@]}" -gt 0 ] || die "there is nothing to copy"

  restic backup --quiet --tag kepler-copy --tag "copy-$stamp" "${leave_out[@]}" -- "${what[@]}"
  write_report --arg at "$(now)" --arg copy "$stamp" '.made_at = $at | .copy = $copy | .problem = null'
  echo "made $stamp"
  [ "${#keys[@]}" = 0 ] || echo "left out: ${#keys[@]} key files. Keep them apart, or the copy opens to nobody." >&2
}

prove_copy() {
  local copy stamp dump db restored
  mkdir -p "$work/restore"
  restic restore latest --quiet --tag kepler-copy --target "$work/restore"
  copy="$work/restore$work/copy"
  [ -s "$copy/stamp" ] || die "the copy has no stamp"
  stamp="$(cat "$copy/stamp")"
  for dump in "$copy"/*.dump; do
    [ -e "$dump" ] || continue
    db="$(basename "$dump" .dump)"
    proof_db="kepler_proof_$(tr -dc a-z0-9 </dev/urandom | head -c 12 || true)"
    createdb --template=template0 "$proof_db"
    pg_restore --no-owner --no-privileges --exit-on-error --dbname="$proof_db" "$dump"
    restored="$(printf '%s\n\\gexec\n' "$count_rows" | psql -XqAt -F ' ' -v ON_ERROR_STOP=1 -d "$proof_db")"
    [ "$restored" = "$(cat "$copy/$db.rows")" ] || die "$db came back with other rows"
    dropdb "$proof_db"
    proof_db=""
  done
  # The keeper reads this small copy to know which one must never go.
  mkdir -p "$work/proof"
  printf '%s\n' "$stamp" >"$work/proof/stamp"
  restic backup --quiet --tag kepler-proof --tag "proves-$stamp" -- "$work/proof"
  write_report --arg at "$(now)" --arg copy "$stamp" '.proven_at = $at | .proven_copy = $copy | .problem = null'
  echo "proven $stamp"
}

prune_copies() {
  local proven
  proven="$(restic snapshots --json --tag kepler-proof |
    jq -r 'sort_by(.time) | last | .tags // [] | map(select(startswith("proves-")))[0] // "" | ltrimstr("proves-")')"
  [[ "$proven" =~ ^[0-9]{8}T[0-9]{6}Z$ ]] || die "no copy was ever proven: nothing is removed"
  [ "$(restic snapshots --json --tag "copy-$proven" | jq length)" -gt 0 ] || die "the proven copy is not here: nothing is removed"
  restic forget --quiet --tag kepler-copy --group-by host --keep-tag "copy-$proven" \
    --keep-daily 7 --keep-weekly 4 --keep-monthly 6
  restic forget --quiet --tag kepler-proof --group-by host --keep-last 8 --prune
  echo "kept $(restic snapshots --json --tag kepler-copy | jq length) copies, the proven one among them"
}

case "$action" in
  make | prove | prune) ;;
  *) die "usage: server-backup.sh make | prove | prune" ;;
esac
exec 9>"$state/lock"
flock -n 9 || die "another copy or proof is running"
rm -rf "$work"
trap finish EXIT
case "$action" in
  make) make_copy ;;
  prove) prove_copy ;;
  prune) prune_copies ;;
esac
