#!/usr/bin/env bash
# Proves on an installed Kepler that "in progress" means somebody is at work (decision 0053).
#
#   scripts/prove-in-progress.sh [path of kepler-api]
#
# Runs that program on a throwaway database with a stand-in for the terminals. The card of a terminal that is gone must
# stop and say why; the card of an agent at work must stay. Exit 0 only when both hold. The live data is never touched.
set -euo pipefail

program="$(readlink -f "${1:-$HOME/.local/lib/kepler/kepler-api}")"
here="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
[ -x "$program" ] || { echo "not a program: $program" >&2; exit 2; }
session="prove-in-progress-$$"
work="$(mktemp -d)"
server=""
finish() {
  [ -z "$server" ] || { kill "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true; }
  "$here/test-db.sh" stop "$session" >/dev/null || true
  rm -rf "$work"
}
trap finish EXIT

database="$("$here/test-db.sh" start "$session" | sed -n 's/^export DATABASE_URL=//p')"
container="kepler-test-pg-${KEPLER_TEST_DB_OWNER:-$(id -un)}-$session"
sql() { docker exec -i "$container" psql -U kepler -d kepler -qtA -v ON_ERROR_STOP=1 -c "$1"; }

cat >"$work/terminals" <<'EOF'
#!/bin/sh
case "$1" in
  machine) echo '{"machines":[]}' ;;
  *) echo '{"terminals":[{"address":"live","agent":"a","status":"working"}]}' ;;
esac
EOF
chmod +x "$work/terminals"

# Nothing of this computer's Kepler reaches it: no home, no settings, no keys.
start() {
  : >"$work/log"
  env -i PATH="$PATH" HOME="$work" DATABASE_URL="$database" KEPLER_ALLOW_EPHEMERAL_VAULT=1 KEPLER_ALLOW_SIGNUP=true \
    KEPLER_HOST=127.0.0.1 KEPLER_PORT=0 KEPLER_TERMINALS="$work/terminals" "$program" >"$work/log" 2>&1 &
  server=$!
  for _ in $(seq 1 100); do
    port="$(sed -n 's/^KEPLER_LISTENING_PORT=//p' "$work/log")"
    [ -z "$port" ] || return 0
    kill -0 "$server" 2>/dev/null || break
    sleep 0.2
  done
  echo "the program did not start:" >&2
  tail -5 "$work/log" >&2
  exit 2
}
stop() { kill "$server"; wait "$server" 2>/dev/null || true; server=""; }

start
answer="$(curl -fsS -m 10 "http://127.0.0.1:$port/api/v1/auth/register" -H 'content-type: application/json' \
  -d '{"email":"prove@example.invalid","password":"kepler-test-pass"}')"
token="$(sed -n 's/.*"token":"\([^"]*\)".*/\1/p' <<<"$answer")"
curl -fsS -m 10 "http://127.0.0.1:$port/api/v1/projects" -H "authorization: Bearer $token" \
  -H 'content-type: application/json' -d '{"name":"Proof"}' >/dev/null
stop

for terminal in gone live; do
  sql "WITH card AS (INSERT INTO project_task_cards (organization_id, project_id, key, title, status, created_by)
         SELECT p.organization_id, p.id, 'PROOF-$terminal', '$terminal', 'in_progress', m.user_id
         FROM projects p JOIN memberships m USING (organization_id) WHERE p.name = 'Proof' LIMIT 1 RETURNING id)
       INSERT INTO card_terminals (card_id, terminal, worked_at) SELECT id, '$terminal', now() - interval '1 hour' FROM card" || {
    echo "NOT PROVED: this Kepler does not know which terminal has a card" >&2
    exit 1
  }
done

start
card() { sql "SELECT status || ' ' || COALESCE(blocked_reason, '') FROM project_task_cards WHERE title = '$1'"; }
for _ in $(seq 1 50); do
  gone="$(card gone)"
  [[ "$gone" == in_progress* ]] || break
  sleep 0.2
done
live="$(card live)"
echo "terminal gone: $gone"
echo "agent at work: $live"
if [[ "$gone" == "blocked Stopped"* && "$live" == in_progress* ]]; then
  echo "PROVED: work without an agent stops, work with an agent goes on"
else
  echo "NOT PROVED" >&2
  exit 1
fi
