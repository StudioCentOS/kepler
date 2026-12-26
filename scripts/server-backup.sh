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
    write_report --arg step "$action" --arg at "$(now)" '.failed[$step] = $at'
  fi
  exit "$code"
}

# `schema.table count` for every ordinary table, in one order.
count_rows="select format('select %L, count(*) from %I.%I', n.nspname || '.' || c.relname, n.nspname, c.relname)
  from pg_class c join pg_namespace n on n.oid = c.relnamespace
  where c.relkind = 'r' and n.nspname !~ '^pg_' and n.nspname <> 'information_schema' order by 1"

# A small copy that says something about a large one: under append-only nothing can be written on the large one.
mark() {
  mkdir -p "$work/mark"
  printf '%s\n' "$2" >"$work/mark/stamp"
  restic backup --quiet --tag "kepler-$1" --tag "$1-$2" -- "$work/mark"
}

# The newest stamp somebody marked; empty when there is none.
marked() {
  restic snapshots --json --tag "kepler-$1" |
    jq -r --arg what "$1-" 'sort_by(.time) | last | .tags // [] | map(select(startswith($what)))[0] // "" | ltrimstr($what)'
}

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

  local what=("$work/copy") leave_out=() one inside
  local -a paths=() keys=()
  IFS=: read -ra paths <<<"${BACKUP_PATHS:-}"
  IFS=: read -ra keys <<<"${BACKUP_KEYS:-}"
  for one in "${paths[@]}"; do
    # A link would be copied as a link, with nothing behind it.
    [[ "$one" = /* ]] && one="$(realpath -e -- "$one")" || die "a path of BACKUP_PATHS is not there"
    what+=("$one")
  done
  local -a real_keys=()
  for one in "${keys[@]}"; do
    [[ "$one" = /* ]] && one="$(realpath -e -- "$one")" || die "a file of BACKUP_KEYS is not there"
    real_keys+=("$one")
    # restic reads a pattern here: these four signs would mean something else.
    leave_out+=(--exclude "$(sed 's/[][*?\\]/\\&/g' <<<"$one")")
  done
  [ -n "${BACKUP_DATABASES:-}" ] || [ "${#paths[@]}" -gt 0 ] || die "there is nothing to copy"

  restic backup --quiet --tag kepler-copy --tag "copy-$stamp" "${leave_out[@]}" -- "${what[@]}"
  inside="$(restic ls --quiet --tag "copy-$stamp" latest)"
  for one in "${real_keys[@]}"; do
    ! grep -qxF -- "$one" <<<"$inside" || die "a key is in copy $stamp: remove that copy where the copies are kept"
  done
  # Written only now: restic keeps a copy also when it could not read every file.
  mark made "$stamp"
  write_report --arg at "$(now)" --arg copy "$stamp" '.made_at = $at | .copy = $copy | .failed.make = null'
  echo "made $stamp"
  [ "${#keys[@]}" = 0 ] || echo "left out: ${#keys[@]} key files. Keep them apart, or the copy opens to nobody." >&2
}

prove_copy() {
  local copy stamp dump db restored
  mkdir -p "$work/restore"
  stamp="$(marked made)"
  [ -n "$stamp" ] || die "there is no complete copy"
  restic restore latest --quiet --verify --tag "copy-$stamp" --target "$work/restore"
  copy="$work/restore$work/copy"
  [ "$(cat "$copy/stamp")" = "$stamp" ] || die "the copy has another stamp"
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
  mark proven "$stamp"
  write_report --arg at "$(now)" --arg copy "$stamp" '.proven_at = $at | .proven_copy = $copy | .failed.prove = null'
  echo "proven $stamp"
}

# The dates are written by the server that made the copies. One that was taken over could date false copies so
# that they push the real ones out, so a copy must have arrived when it says: after the last visit, not ahead of now.
check_dates() {
  local seen="$state/seen" visit="$state/last-visit" id time at last=0 limit
  limit=$(($(date +%s) + 600))
  touch "$seen"
  [ ! -s "$visit" ] || last="$(cat "$visit")"
  restic snapshots --json | jq -r '.[] | "\(.id) \(.time)"' >"$work/all"
  while read -r id time; do
    at="$(date -d "$time" +%s)"
    [ "$at" -le "$limit" ] || die "a copy is dated in the future: nothing is removed"
    grep -qxF "$id" "$seen" || [ "$at" -ge $((last - 3600)) ] || die "a new copy has an old date: nothing is removed"
  done <"$work/all"
}

prune_copies() {
  local proven id time
  mkdir -p "$work"
  check_dates
  proven="$(marked proven)"
  [[ "$proven" =~ ^[0-9]{8}T[0-9]{6}Z$ ]] || die "no copy was ever proven: nothing is removed"
  [ "$(restic snapshots --json --tag "copy-$proven" | jq length)" -gt 0 ] || die "the proven copy is not here: nothing is removed"
  # A copy without its mark is not complete. It must not take the place of a good one of the same day.
  restic snapshots --json | jq -r '
    [.[].tags // [] | .[] | select(startswith("made-")) | ltrimstr("made-")] as $made
    | .[] | select((.tags // []) | index("kepler-copy"))
    | select([.tags[] | select(startswith("copy-")) | ltrimstr("copy-")] | inside($made) | not)
    | "\(.id) \(.time)"' >"$work/incomplete"
  while read -r id time; do
    # Younger than a day: it may still be on its way.
    [ "$(date -d "$time" +%s)" -gt $(($(date +%s) - ${BACKUP_INCOMPLETE_SECONDS:-86400})) ] || restic forget --quiet "$id"
  done <"$work/incomplete"
  restic forget --quiet --tag kepler-copy --group-by host --keep-tag "copy-$proven" \
    --keep-daily 7 --keep-weekly 4 --keep-monthly 6
  restic forget --quiet --tag kepler-made --group-by host --keep-within 1y
  restic forget --quiet --tag kepler-proven --group-by host --keep-last 8
  # On its own: `forget --prune` frees nothing when that same command forgets nothing.
  restic prune --quiet
  restic snapshots --json | jq -r '.[].id' >"$state/seen"
  date +%s >"$state/last-visit"
  echo "kept $(restic snapshots --json --tag kepler-copy | jq length) copies, the proven one among them"
}

case "$action" in
  make | prove | prune) ;;
  *) die "usage: server-backup.sh make | prove | prune" ;;
esac
exec 9>"$state/lock"
# A copy asked for during a proof waits for its turn: skipped in silence, nobody would know.
flock -w 7200 9 || die "another copy or proof has been running for two hours"
rm -rf "$work"
trap finish EXIT
case "$action" in
  make) make_copy ;;
  prove) prove_copy ;;
  prune) prune_copies ;;
esac
