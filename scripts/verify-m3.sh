#!/usr/bin/env bash
set -euo pipefail

DB_URL="${DATABASE_URL:-postgres://kepler:kepler@127.0.0.1:5433/kepler}"
API_PORT="${KEPLER_TEST_PORT:-18080}"
API_URL="http://127.0.0.1:${API_PORT}"
API_PID=""

cleanup() {
  if [ -n "${API_PID}" ] && kill -0 "${API_PID}" 2>/dev/null; then
    kill "${API_PID}" 2>/dev/null || true
    wait "${API_PID}" 2>/dev/null || true
  fi
}
trap cleanup EXIT

start_api() {
  DATABASE_URL="${DB_URL}" KEPLER_HOST="127.0.0.1" KEPLER_PORT="${API_PORT}" \
    KEPLER_CORS_ORIGIN="http://localhost:3000" KEPLER_ALLOW_SIGNUP=true KEPLER_ALLOW_EPHEMERAL_VAULT=1 \
    cargo run -q -p kepler-control-plane --bin kepler-api >/tmp/kepler-verify-api.log 2>&1 &
  API_PID=$!
  # 60s of readiness: first boot runs every migration, which takes longer
  # than 15s on a loaded self-hosted runner.
  for _ in $(seq 1 240); do
    if curl -fsS "${API_URL}/health" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.25
  done
  echo "kepler-api failed to start" >&2
  cat /tmp/kepler-verify-api.log >&2
  exit 1
}

stop_api() {
  if [ -n "${API_PID}" ] && kill -0 "${API_PID}" 2>/dev/null; then
    kill "${API_PID}"
    wait "${API_PID}" 2>/dev/null || true
    API_PID=""
  fi
}

echo "=== 1. Building binaries ==="
# Two builds, the API last. Built together, the packages share one feature set; `cargo run -p
# kepler-control-plane` in start_api resolves its own, and a mismatch rebuilds the API inside the 60 s
# start-up window.
CARGO_BUILD_JOBS=2 cargo build -q -p kepler-cli --bin kepler
CARGO_BUILD_JOBS=2 cargo build -q -p kepler-control-plane --bin kepler-api

echo "=== 2. Starting kepler-api against PostgreSQL ==="
start_api

echo "=== 3. Testing Auth & RBAC ==="
unauth_discover="$(curl -s -o /dev/null -w '%{http_code}' "${API_URL}/api/v1/agents/discover")"
[ "${unauth_discover}" = "401" ] || { echo "Expected 401, got ${unauth_discover}"; exit 1; }

ts="$(date +%s)-${RANDOM}"
reg_a="$(curl -fsS -X POST "${API_URL}/api/v1/auth/register" -H 'content-type: application/json' \
  -d "{\"email\":\"m3-a-${ts}@example.com\",\"password\":\"kepler-test-pass\"}")"
token_a="$(printf '%s' "${reg_a}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')"

reg_b="$(curl -fsS -X POST "${API_URL}/api/v1/auth/register" -H 'content-type: application/json' \
  -d "{\"email\":\"m3-b-${ts}@example.com\",\"password\":\"kepler-test-pass\"}")"
token_b="$(printf '%s' "${reg_b}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')"

echo "=== 4. Testing Discovery & Capability Matrix ==="
discover_json="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/agents/discover")"
printf '%s' "${discover_json}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["summary"]["executables_found"] >= 3, f"expected >= 3 CLIs, got {d}"
assert d["summary"]["verified_integrations"] >= 3, f"expected >= 3 verified, got {d}"
for a in d["agents"]:
    assert a["capabilities"]["resume"] in ("supported", "unsupported", "unknown")
print("Discovery OK:", d["summary"]["executables_found"], "CLIs,", d["summary"]["verified_integrations"], "verified")
'

echo "=== 5. Testing Project, Spawn, Input, DB Events, and SSE Last-Event-ID ==="
proj="$(curl -fsS -X POST -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"name":"M3 Gate Project"}' "${API_URL}/api/v1/projects")"
proj_id="$(printf '%s' "${proj}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"

sess="$(curl -fsS -X POST -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"project_id\":\"${proj_id}\",\"runtime\":\"generic_cli\",\"command\":\"sh\",\"args\":[\"-c\"],\"prompt\":\"read line; echo line1:\$line; sleep 0.1; echo line2:done\"}" \
  "${API_URL}/api/v1/agents/sessions")"
sess_id="$(printf '%s' "${sess}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"

# Cross-tenant isolation check
cross="$(curl -s -o /dev/null -w '%{http_code}' -H "authorization: Bearer ${token_b}" "${API_URL}/api/v1/agents/sessions/${sess_id}")"
[ "${cross}" = "422" ] || { echo "Expected 422 cross-tenant isolation, got ${cross}"; exit 1; }

curl -fsS -X POST -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"input":"kepler-stdin\n"}' "${API_URL}/api/v1/agents/sessions/${sess_id}/input"

for _ in $(seq 1 40); do
  detail="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/agents/sessions/${sess_id}")"
  st="$(printf '%s' "${detail}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["session"]["status"])')"
  output_event_count="$(printf '%s' "${detail}" | python3 -c 'import json,sys; print(sum(1 for event in json.load(sys.stdin)["events"] if event["kind"] == "output"))')"
  if [ "${st}" != "running" ] && [ "${output_event_count}" -ge 2 ]; then
    break
  fi
  sleep 0.1
done

output_event_ids="$(printf '%s' "${detail}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["session"]["status"] == "completed", d["session"]
assert d["session"]["exit_code"] == 0, d["session"]
assert "line1:kepler-stdin" in d["output_history"], d["output_history"]
assert "line2:done" in d["output_history"], d["output_history"]
output_events = [event for event in d["events"] if event["kind"] == "output"]
assert len(output_events) >= 2, output_events
print(output_events[0]["id"])
print(output_events[1]["id"])
')"
first_ev_id="$(printf '%s\n' "${output_event_ids}" | sed -n '1p')"
second_ev_id="$(printf '%s\n' "${output_event_ids}" | sed -n '2p')"

# SSE replay test with Last-Event-ID
sse_all="$(curl -fsS --max-time 2 -H "authorization: Bearer ${token_a}" -H "Last-Event-ID: 0" \
  "${API_URL}/api/v1/agents/sessions/${sess_id}/stream" || true)"
sse_after="$(curl -fsS --max-time 2 -H "authorization: Bearer ${token_a}" -H "Last-Event-ID: ${first_ev_id}" \
  "${API_URL}/api/v1/agents/sessions/${sess_id}/stream" || true)"

python3 -c '
import sys
all_txt, after_txt, first_id, second_id = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
assert f"id: {first_id}" in all_txt, "first event missing from full SSE replay"
assert f"id: {first_id}" not in after_txt, "first event should be skipped when Last-Event-ID is set"
assert f"id: {second_id}" in after_txt, "second output event missing after Last-Event-ID"
print("SSE Last-Event-ID replay OK")
' "${sse_all}" "${sse_after}" "${first_ev_id}" "${second_ev_id}"

echo "=== 6. Testing Restart Recovery ==="
long_sess="$(curl -fsS -X POST -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"project_id\":\"${proj_id}\",\"runtime\":\"generic_cli\",\"command\":\"sh\",\"args\":[\"-c\"],\"prompt\":\"sleep 30\"}" \
  "${API_URL}/api/v1/agents/sessions")"
long_id="$(printf '%s' "${long_sess}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"

stop_api
start_api

recovered="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/agents/sessions/${long_id}")"
printf '%s' "${recovered}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["session"]["status"] == "interrupted", d["session"]
assert any(ev["kind"] == "recovery" for ev in d["events"]), d["events"]
print("Restart recovery OK: orphaned session marked interrupted with recovery event")
'

echo "=== 7. Testing Kill Switch ==="
ks1="$(curl -fsS -X POST -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"project_id\":\"${proj_id}\",\"runtime\":\"generic_cli\",\"command\":\"sh\",\"args\":[\"-c\"],\"prompt\":\"sleep 30\"}" \
  "${API_URL}/api/v1/agents/sessions" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
ks2="$(curl -fsS -X POST -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"project_id\":\"${proj_id}\",\"runtime\":\"generic_cli\",\"command\":\"sh\",\"args\":[\"-c\"],\"prompt\":\"sleep 30\"}" \
  "${API_URL}/api/v1/agents/sessions" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"

ks_resp="$(curl -fsS -X POST -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/agents/sessions/kill-switch")"
python3 -c '
import json, sys
resp = json.loads(sys.argv[1])
ids = set(resp["terminated_session_ids"])
assert sys.argv[2] in ids and sys.argv[3] in ids, resp
print("Kill switch OK: terminated", len(ids), "sessions")
' "${ks_resp}" "${ks1}" "${ks2}"

echo "ALL M3 POSTGRESQL / AUTH / SSE / RECOVERY / KILL-SWITCH CHECKS PASSED"
