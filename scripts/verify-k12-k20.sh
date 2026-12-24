#!/usr/bin/env bash
# End-to-end verification for K12-K20 against a real PostgreSQL 16.
#
# It starts its own kepler-api on KEPLER_TEST_PORT (default 18081) and drives
# every engine over HTTP with a real account and tenant:
#   K12  knowledge index/query/explain/impact
#   K13  skills import (unreviewed) -> review -> contextual selection
#   K15  research experiment baseline/candidate/keep + approval gate
#   K16  deep research evidence ledger
#   K17  creative brief -> Visual QA gate -> approval
#   K18  automations (daily-self-evolve seed, run, pause)
#   K20  cross-repository impact with tenant isolation
#
# Usage: DATABASE_URL=postgres://kepler:kepler@127.0.0.1:5433/kepler ./scripts/verify-k12-k20.sh
set -euo pipefail

DB_URL="${DATABASE_URL:-postgres://kepler:kepler@127.0.0.1:5433/kepler}"
API_PORT="${KEPLER_TEST_PORT:-18081}"
API_URL="http://127.0.0.1:${API_PORT}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/kepler-k12-k20.XXXXXX")"
API_PID=""

cleanup() {
  if [ -n "${API_PID}" ] && kill -0 "${API_PID}" 2>/dev/null; then
    kill "${API_PID}" 2>/dev/null || true
    wait "${API_PID}" 2>/dev/null || true
  fi
  rm -rf "${WORK}"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

json() { python3 -c "import json,sys; print(json.load(sys.stdin)$1)"; }

echo "=== 1. Building binaries ==="
CARGO_BUILD_JOBS=2 cargo build -q -p kepler-control-plane --bin kepler-api

echo "=== 1b. PostgreSQL-backed TeamStore concurrency tests ==="
KEPLER_TEST_DATABASE_URL="${DB_URL}" CARGO_BUILD_JOBS=2 \
  cargo test -q -p kepler-control-plane --lib teams::store

echo "=== 2. Starting kepler-api against PostgreSQL ==="
DATABASE_URL="${DB_URL}" KEPLER_HOST="127.0.0.1" KEPLER_PORT="${API_PORT}" \
  KEPLER_CORS_ORIGIN="http://localhost:3000" KEPLER_ALLOW_SIGNUP=true KEPLER_ALLOW_EPHEMERAL_VAULT=1 \
  ./target/debug/kepler-api >"${WORK}/api.log" 2>&1 &
API_PID=$!
for _ in $(seq 1 240); do
  if curl -fsS "${API_URL}/health" >/dev/null 2>&1; then
    break
  fi
  if ! kill -0 "${API_PID}" 2>/dev/null; then
    cat "${WORK}/api.log" >&2
    fail "kepler-api exited before becoming healthy"
  fi
  sleep 0.25
done
curl -fsS "${API_URL}/health" >/dev/null || { cat "${WORK}/api.log" >&2; fail "kepler-api not healthy"; }

ts="$(date +%s)-${RANDOM}"
register() {
  curl -fsS -X POST "${API_URL}/api/v1/auth/register" -H 'content-type: application/json' \
    -d "{\"email\":\"$1-${ts}@example.com\",\"password\":\"kepler-test-pass\"}" | json '["token"]'
}
token_a="$(register k12a)"
token_b="$(register k12b)"
[ -n "${token_a}" ] && [ -n "${token_b}" ] || fail "registration returned no token"

echo "=== 2b. Team builder: project agents, immutable roster versions and run pinning ==="
team_project="$(curl -fsS -X POST "${API_URL}/api/v1/projects" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"name":"Team Builder Gate"}')"
team_project_id="$(printf '%s' "${team_project}" | json '["id"]')"
[ -n "${team_project_id}" ] || fail "team builder project was not created"

project_agents="$(curl -fsS --get "${API_URL}/api/v1/agents" \
  -H "authorization: Bearer ${token_a}" --data-urlencode "project_id=${team_project_id}")"
printf '%s' "${project_agents}" | python3 -c '
import json, sys
payload = json.load(sys.stdin)
agents = payload["agents"] if isinstance(payload, dict) else payload
assert len(agents) >= 13, f"project agent list must include organization-wide verticals, got {len(agents)}"
assert any(a["slug"] == "orchestrator" and a["project_id"] is None for a in agents), agents
assert all(a["organization_id"] for a in agents), agents
print("Team builder agent pool OK:", len(agents), "organization/project agents")
'

team_before="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/projects/${team_project_id}/team")"
team_version_before="$(printf '%s' "${team_before}" | json '["current_version"]["version"]')"
team_version_id_before="$(printf '%s' "${team_before}" | json '["current_version"]["id"]')"
team_members_before="$(printf '%s' "${team_before}" | json '["members"]')"
[ -n "${team_version_id_before}" ] || fail "new project team has no current version"
[ "${team_version_before}" = "1" ] || fail "new project initial roster was not seeded into version 1 (got ${team_version_before})"
printf '%s' "${team_before}" | python3 -c '
import json, sys
team = json.load(sys.stdin)
members = team["members"]
roles = [m["role"] for m in members]
assert len(members) >= 13, f"expected coordinator plus seeded vertical agents, got {len(members)}"
assert roles.count("coordinator") == 1, roles
assert roles.count("worker") >= 1, roles
print("Team builder seeded roster OK:", len(members), "members")
'

team_run="$(curl -fsS -X POST "${API_URL}/api/v1/runs" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"project_id\":\"$team_project_id\",\"goal\":\"pin the current team roster\"}")"
team_run_id="$(printf '%s' "${team_run}" | json '["id"]')"
team_run_version="$(printf '%s' "${team_run}" | json '["team_version_id"]')"
[ "${team_run_version}" = "${team_version_id_before}" ] || fail "run did not pin the current team version"

team_update_payload="$(printf '%s' "${team_before}" | python3 -c '
import json, sys
team = json.load(sys.stdin)
print(json.dumps({
    "note": "PostgreSQL team builder integration test",
    "members": [{
        "agent_id": m["agent_id"],
        "role": m["role"],
        "vertical": m.get("vertical"),
        "budget_limit_cents": m.get("budget_limit_cents"),
    } for m in team["members"]],
}))
')"
team_after="$(curl -fsS -X PUT "${API_URL}/api/v1/projects/${team_project_id}/team" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "${team_update_payload}")"
team_version_after="$(printf '%s' "${team_after}" | json '["current_version"]["version"]')"
[ "${team_version_after}" -eq "$((team_version_before + 1))" ] || fail "team update did not create exactly one new version"
team_run_after="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/runs/${team_run_id}")"
team_run_version_after="$(printf '%s' "${team_run_after}" | json '["team_version_id"]')"
[ "${team_run_version_after}" = "${team_version_id_before}" ] || fail "existing run was moved to the new team version"
echo "Team builder PostgreSQL gate OK (global agents listed, roster versioned, existing run pin preserved)"

echo "=== 2c. Scoped Brain: private owner, team/project/agent promotion and version history ==="
member_token="$(register k12-brain-member)"
owner_me="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/auth/me")"
member_me="$(curl -fsS -H "authorization: Bearer ${member_token}" "${API_URL}/api/v1/auth/me")"
organization_id="$(printf '%s' "${owner_me}" | json '["organization"]["id"]')"
owner_user_id="$(printf '%s' "${owner_me}" | json '["user"]["id"]')"
member_user_id="$(printf '%s' "${member_me}" | json '["user"]["id"]')"
member_org_id="$(printf '%s' "${member_me}" | json '["organization"]["id"]')"
[ "${organization_id}" != "${member_org_id}" ] || fail "the secondary registration unexpectedly shares the owner organization"
psql "${DB_URL}" -v ON_ERROR_STOP=1 -c "INSERT INTO memberships (organization_id, user_id, role, created_at) VALUES ('${organization_id}', '${member_user_id}', 'member', '1970-01-01T00:00:00Z') ON CONFLICT (organization_id, user_id) DO UPDATE SET role = 'member', created_at = '1970-01-01T00:00:00Z'" >/dev/null
member_me_same_org="$(curl -fsS -H "authorization: Bearer ${member_token}" "${API_URL}/api/v1/auth/me")"
member_org_after="$(printf '%s' "${member_me_same_org}" | json '["organization"]["id"]')"
[ "${member_org_after}" = "${organization_id}" ] || fail "secondary member auth did not resolve the shared organization"

owner_entry="$(curl -fsS -X POST "${API_URL}/api/v1/brain/entries" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"scope":"owner","kind":"preference","title":"Owner private rule","content":"Only the creating user can read this private entry.","tags":["private","owner"]}')"
owner_entry_id="$(printf '%s' "${owner_entry}" | json '["id"]')"
[ "$(printf '%s' "${owner_entry}" | json '["scope"]')" = "owner" ] || fail "private entry scope not persisted"
curl -fsS -X PATCH "${API_URL}/api/v1/brain/entries/${owner_entry_id}" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"status":"active"}' >/dev/null

owner_list_code="$(curl -s -o /dev/null -w '%{http_code}' -G "${API_URL}/api/v1/brain/entries" \
  -H "authorization: Bearer ${member_token}" --data-urlencode "scope=owner")"
[ "${owner_list_code}" = "403" ] || fail "a non-owner could list Owner Brain entries (HTTP ${owner_list_code})"
private_read_code="$(curl -s -o /dev/null -w '%{http_code}' -H "authorization: Bearer ${member_token}" "${API_URL}/api/v1/brain/entries/${owner_entry_id}")"
[ "${private_read_code}" = "403" ] || fail "same-organization member could read another owner's private entry (HTTP ${private_read_code})"

team_id="$(printf '%s' "${team_before}" | json '["team"]["id"]')"

# The Brain of a team is the project's: only the people in the project write there.
outsider_draft_code="$(curl -s -o /dev/null -w '%{http_code}' -X POST "${API_URL}/api/v1/brain/entries" \
  -H "authorization: Bearer ${member_token}" -H 'content-type: application/json' \
  -d "{\"scope\":\"team\",\"scope_id\":\"$team_id\",\"kind\":\"context\",\"title\":\"From outside\",\"content\":\"Written by someone who is not in the project.\"}")"
[ "${outsider_draft_code}" = "422" ] || fail "someone outside the project wrote in its Team Brain (HTTP ${outsider_draft_code})"
curl -fsS -X POST "${API_URL}/api/v1/projects/${team_project_id}/members" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"userId\":\"$member_user_id\"}" >/dev/null

member_draft="$(curl -fsS -X POST "${API_URL}/api/v1/brain/entries" \
  -H "authorization: Bearer ${member_token}" -H 'content-type: application/json' \
  -d "{\"scope\":\"team\",\"scope_id\":\"$team_id\",\"kind\":\"context\",\"title\":\"Member proposal\",\"content\":\"A draft proposed by a project member.\"}")"
member_draft_id="$(printf '%s' "${member_draft}" | json '["id"]')"
curl -fsS -X PATCH "${API_URL}/api/v1/brain/entries/${member_draft_id}" \
  -H "authorization: Bearer ${member_token}" -H 'content-type: application/json' \
  -d '{"title":"Member proposal revised"}' >/dev/null
member_activate_code="$(curl -s -o /dev/null -w '%{http_code}' -X PATCH "${API_URL}/api/v1/brain/entries/${member_draft_id}" \
  -H "authorization: Bearer ${member_token}" -H 'content-type: application/json' \
  -d '{"status":"active"}')"
[ "${member_activate_code}" = "403" ] || fail "a member activated a shared Brain entry (HTTP ${member_activate_code})"
curl -fsS -X PATCH "${API_URL}/api/v1/brain/entries/${member_draft_id}" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"status":"active"}' >/dev/null
member_active_edit_code="$(curl -s -o /dev/null -w '%{http_code}' -X PATCH "${API_URL}/api/v1/brain/entries/${member_draft_id}" \
  -H "authorization: Bearer ${member_token}" -H 'content-type: application/json' \
  -d '{"title":"Unauthorized active edit"}')"
[ "${member_active_edit_code}" = "403" ] || fail "a member modified an active shared Brain entry (HTTP ${member_active_edit_code})"

owner_promotion="$(curl -fsS -X POST "${API_URL}/api/v1/brain/entries/${owner_entry_id}/promote" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"target_scope\":\"team\",\"target_id\":\"$team_id\"}")"
owner_promoted_id="$(printf '%s' "${owner_promotion}" | json '["id"]')"
owner_source_id="$(printf '%s' "${owner_promotion}" | json '["source_entry_id"]')"
[ "${owner_source_id}" = "${owner_entry_id}" ] || fail "Owner -> Team promotion lost source provenance"

curl -fsS -X PATCH "${API_URL}/api/v1/brain/entries/${owner_promoted_id}" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"status":"active"}' >/dev/null
team_promotion_code="$(curl -s -o /dev/null -w '%{http_code}' -X POST "${API_URL}/api/v1/brain/entries/${owner_promoted_id}/promote" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"target_scope\":\"agent\",\"target_id\":\"$(printf '%s' "${project_agents}" | python3 -c 'import json,sys; d=json.load(sys.stdin); a=d["agents"] if isinstance(d,dict) else d; print(a[0]["id"])')\"}")"
[ "${team_promotion_code}" = "422" ] || fail "Team Brain skipped the Project level (HTTP ${team_promotion_code})"

team_to_project="$(curl -fsS -X POST "${API_URL}/api/v1/brain/entries/${owner_promoted_id}/promote" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"target_scope\":\"project\",\"target_id\":\"$team_project_id\"}")"
project_entry_id="$(printf '%s' "${team_to_project}" | json '["id"]')"
project_source_id="$(printf '%s' "${team_to_project}" | json '["source_entry_id"]')"
[ "${project_source_id}" = "${owner_promoted_id}" ] || fail "Team -> Project promotion lost source provenance"

curl -fsS -X PATCH "${API_URL}/api/v1/brain/entries/${project_entry_id}" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"status":"active"}' >/dev/null
global_agent_id="$(printf '%s' "${project_agents}" | python3 -c 'import json,sys; d=json.load(sys.stdin); a=d["agents"] if isinstance(d,dict) else d; print(next(x["id"] for x in a if x["project_id"] is None))')"
global_promotion_code="$(curl -s -o /dev/null -w '%{http_code}' -X POST "${API_URL}/api/v1/brain/entries/${project_entry_id}/promote" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"target_scope\":\"agent\",\"target_id\":\"$global_agent_id\"}")"
[ "${global_promotion_code}" = "403" ] || fail "Project Brain leaked into an organization-wide agent (HTTP ${global_promotion_code})"

brain_agent="$(curl -fsS -X POST "${API_URL}/api/v1/agents" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"project_id\":\"$team_project_id\",\"name\":\"Brain Scoped Agent\",\"runtime\":\"generic_cli\",\"command\":\"sh\",\"args\":[],\"env\":{},\"allowed_tools\":[],\"disallowed_tools\":[],\"model\":null,\"enabled\":true}")"
brain_agent_id="$(printf '%s' "${brain_agent}" | json '["id"]')"
[ -n "${brain_agent_id}" ] || fail "project-scoped Brain agent was not created"
project_to_agent="$(curl -fsS -X POST "${API_URL}/api/v1/brain/entries/${project_entry_id}/promote" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"target_scope\":\"agent\",\"target_id\":\"$brain_agent_id\"}")"
agent_entry_id="$(printf '%s' "${project_to_agent}" | json '["id"]')"
agent_source_id="$(printf '%s' "${project_to_agent}" | json '["source_entry_id"]')"
[ "${agent_source_id}" = "${project_entry_id}" ] || fail "Project -> Agent promotion lost source provenance"

owner_versions="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/brain/entries/${owner_entry_id}/versions")"
printf '%s' "${owner_versions}" | python3 -c '
import json, sys
items = json.load(sys.stdin)
assert [v["version"] for v in items] == [2, 1], items
assert items[0]["status"] == "active", items
print("Scoped Brain version history OK")
'
member_project_read="$(curl -s -o /dev/null -w '%{http_code}' -H "authorization: Bearer ${token_b}" "${API_URL}/api/v1/brain/entries/${project_entry_id}")"
[ "${member_project_read}" = "404" ] || fail "another organization read a scoped Brain entry (HTTP ${member_project_read})"
echo "Scoped Brain PostgreSQL gate OK (owner privacy, four scopes, linear promotion, provenance and history)"

echo "=== 3. K12: knowledge graph index / query / explain / impact ==="
repo="${WORK}/repo"
mkdir -p "${repo}"
cat >"${repo}/a.ts" <<'EOF'
import { helper } from './b';
export function main() { return helper(); }
EOF
cat >"${repo}/b.ts" <<'EOF'
export function helper() { return 42; }
EOF

index_resp="$(curl -fsS -X POST "${API_URL}/api/v1/knowledge/index" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"name\":\"fixture-repo\",\"root_path\":\"${repo}\"}")"
repo_id="$(printf '%s' "${index_resp}" | json '["repository"]["id"]')"
printf '%s' "${index_resp}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["repository"]["status"] == "indexed", d
assert d["repository"]["files_indexed"] == 2, d["repository"]["files_indexed"]
assert d["nodes_count"] >= 3, d["nodes_count"]
assert d["edges_count"] >= 2, d["edges_count"]
assert d["cycles"] == [], d["cycles"]
print("K12 index OK:", d["nodes_count"], "nodes,", d["edges_count"], "edges")
'

query_hits="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/knowledge/query?q=helper")"
printf '%s' "${query_hits}" | python3 -c '
import json, sys
nodes = json.load(sys.stdin)
assert any(n["name"] == "helper" for n in nodes), nodes
print("K12 query OK")
'

explain="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/knowledge/explain?symbol=helper")"
printf '%s' "${explain}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["definitions"], d
assert any(e["confidence_kind"] in ("extracted", "inferred") for e in d["incoming"] + d["outgoing"]), d
assert any(e["confidence_kind"] == "extracted" for e in d["incoming"] + d["outgoing"]), d
print("K12 explain OK:", len(d["definitions"]), "definitions")
'

impact="$(curl -fsS -X POST "${API_URL}/api/v1/knowledge/impact" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"repository_id\":\"${repo_id}\",\"changed_files\":[\"b.ts\"]}")"
printf '%s' "${impact}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert "a.ts" in d["impacted_files"], d
assert d["impacted_nodes_count"] >= 1, d
print("K12 impact OK:", d["impacted_files"])
'

echo "=== 4. K13: skills import -> review -> contextual selection ==="
import_body="$(python3 - <<'PY'
import json
md = """---
name: demo-skill
description: Prove the skills registry end to end
---
# Demo Skill

Run the verification.
"""
print(json.dumps({"markdown": md, "author": "kepler-e2e", "license": "MIT",
                  "source_repo": "autcir/kepler", "source_commit": "e2e"}))
PY
)"
imported="$(curl -fsS -X POST "${API_URL}/api/v1/skills/import" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' -d "${import_body}")"
skill_id="$(printf '%s' "${imported}" | json '["id"]')"
printf '%s' "${imported}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["review_status"] == "unreviewed", d
assert d["enabled"] is False, d
assert len(d["content_sha256"]) == 64, d
print("K13 import OK (unreviewed, sha256 recorded)")
'

pre_review="$(curl -fsS -X POST "${API_URL}/api/v1/skills/select" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"task_query":"demo","target_cli":"claude_code"}')"
[ "${pre_review}" = "[]" ] || fail "unreviewed skill must not be selectable: ${pre_review}"

curl -fsS -o /dev/null -X POST "${API_URL}/api/v1/skills/${skill_id}/review" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"approved":true,"enabled":true,"allow_scripts":false}'

selected="$(curl -fsS -X POST "${API_URL}/api/v1/skills/select" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"task_query":"demo verification","target_cli":"claude_code"}')"
printf '%s' "${selected}" | python3 -c '
import json, sys
skills = json.load(sys.stdin)
assert any(s["slug"] == "demo-skill" for s in skills), skills
assert any(s["adaptation"]["mode"] == "native_file" for s in skills), skills
print("K13 review + contextual selection OK")
'
prompt_context="$(curl -fsS -X POST "${API_URL}/api/v1/skills/select" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"task_query":"demo","target_cli":"codex"}')"
printf '%s' "${prompt_context}" | python3 -c '
import json, sys
skills = json.load(sys.stdin)
assert any(s["adaptation"]["mode"] == "prompt_context" for s in skills), skills
print("K13 multi-CLI adaptation OK (native_file + prompt_context)")
'

echo "=== 5. K15: research experiment baseline -> candidate -> keep + approval gate ==="
bench="${WORK}/bench"
mkdir -p "${bench}"
printf '#!/bin/sh\necho "latency=42"\nexit 0\n' >"${bench}/bench.sh"
chmod +x "${bench}/bench.sh"

baseline="$(curl -fsS -X POST "${API_URL}/api/v1/research/experiments/run" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"title\":\"latency probe\",\"hypothesis\":\"sh is fast\",\"metric_name\":\"latency\",\"direction\":\"minimize\",\"working_directory\":\"${bench}\",\"program\":\"sh\",\"args\":[\"bench.sh\"]}")"
baseline_id="$(printf '%s' "${baseline}" | json '["id"]')"
printf '%s' "${baseline}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["tests_passed"] is True, d
assert d["candidate_value"] == 42.0, d
assert d["decision"] == "baseline_recorded", d
print("K15 baseline OK")
'

candidate="$(curl -fsS -X POST "${API_URL}/api/v1/research/experiments/run" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"title\":\"latency probe 2\",\"hypothesis\":\"baseline 100\",\"metric_name\":\"latency\",\"direction\":\"minimize\",\"working_directory\":\"${bench}\",\"program\":\"sh\",\"args\":[\"bench.sh\"],\"baseline_value\":100}")"
candidate_id="$(printf '%s' "${candidate}" | json '["id"]')"
printf '%s' "${candidate}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["decision"] == "keep", d
print("K15 candidate keep OK")
'

code="$(curl -s -o /dev/null -w '%{http_code}' -X POST "${API_URL}/api/v1/research/experiments/${candidate_id}/approve" \
  -H "authorization: Bearer ${token_a}")"
[ "${code}" = "204" ] || fail "expected 204 approving a keep experiment, got ${code}"
code="$(curl -s -o /dev/null -w '%{http_code}' -X POST "${API_URL}/api/v1/research/experiments/${baseline_id}/approve" \
  -H "authorization: Bearer ${token_a}")"
[ "${code}" = "422" ] || fail "expected 422 approving a baseline_recorded experiment, got ${code}"
echo "K15 approval gate OK (keep -> 204, baseline_recorded -> 422)"

echo "=== 5b. K15b: fixed evaluation contract -> keep/discard/crash ledger ==="
contract_dir="${WORK}/contract"
mkdir -p "${contract_dir}"
printf '#!/bin/sh\necho "latency=$(cat candidate.txt)"\n' >"${contract_dir}/bench.sh"
chmod +x "${contract_dir}/bench.sh"
printf 'judge v1\n' >"${contract_dir}/arbiter.txt"
printf '42\n' >"${contract_dir}/candidate.txt"

contract="$(curl -fsS -X POST "${API_URL}/api/v1/research/contracts" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d "{\"title\":\"fixed probe\",\"hypothesis\":\"42 baseline\",\"metric_name\":\"latency\",\"direction\":\"minimize\",\"working_directory\":\"${contract_dir}\",\"measurement_command\":[\"sh\",\"bench.sh\"],\"arbiter_paths\":[\"bench.sh\",\"arbiter.txt\"]}")"
contract_id="$(printf '%s' "${contract}" | json '["id"]')"
printf '%s' "${contract}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["measurement_command"] == ["sh", "bench.sh"], d
assert set(d["arbiter_sha256"]) == {"bench.sh", "arbiter.txt"}, d
print("K15b contract declared OK")
'

attempt="$(curl -fsS -X POST "${API_URL}/api/v1/research/contracts/${contract_id}/attempts" \
  -H "authorization: Bearer ${token_a}")"
printf '%s' "${attempt}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["status"] == "keep", d
assert d["reason"] == "baseline", d
assert d["candidate_value"] == 42.0, d
assert d["seq"] > 0, d
print("K15b baseline keep OK")
'

printf '50\n' >"${contract_dir}/candidate.txt"
discard="$(curl -fsS -X POST "${API_URL}/api/v1/research/contracts/${contract_id}/attempts" \
  -H "authorization: Bearer ${token_a}")"
printf '%s' "${discard}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["status"] == "discard", d
assert d["baseline_value"] == 42.0, d
assert d["candidate_value"] == 50.0, d
print("K15b discard OK")
'

printf 'judge tampered\n' >"${contract_dir}/arbiter.txt"
crash="$(curl -fsS -X POST "${API_URL}/api/v1/research/contracts/${contract_id}/attempts" \
  -H "authorization: Bearer ${token_a}")"
printf '%s' "${crash}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["status"] == "crash", d
assert "arbiter_modified" in d["reason"], d
print("K15b arbiter tamper crash OK")
'

ledger="$(curl -fsS -H "authorization: Bearer ${token_a}" \
  "${API_URL}/api/v1/research/contracts/${contract_id}/ledger")"
printf '%s' "${ledger}" | python3 -c '
import json, sys
rows = json.load(sys.stdin)
assert [r["status"] for r in rows] == ["keep", "discard", "crash"], rows
assert [r["seq"] for r in rows] == sorted(r["seq"] for r in rows), rows
print("K15b append-only ledger OK")
'

echo "=== 6. K16: deep research evidence ledger ==="
report="$(curl -fsS -X POST "${API_URL}/api/v1/research/reports" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"topic":"Tree-sitter indexing","questions":["Which languages?"],"sources":[{"url":"https://example.org/spec","excerpt":"4 languages"}],"claims":[{"statement":"4 languages","source_url":"https://example.org/spec","status":"verified"}]}')"
printf '%s' "${report}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["topic"] == "Tree-sitter indexing", d
assert len(d["sources"]) == 1, d
assert d["claims"][0]["status"] == "verified", d
print("K16 report OK (sources + verified claim persisted)")
'
listed="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/research/reports")"
printf '%s' "${listed}" | python3 -c '
import json, sys
assert any(r["topic"] == "Tree-sitter indexing" for r in json.load(sys.stdin)), "report missing from list"
print("K16 report listing OK")
'

echo "=== 7. K17: creative brief -> Visual QA gate -> approval ==="
brief="$(curl -fsS -X POST "${API_URL}/api/v1/creative/briefs" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"title":"Lab dashboard","art_direction":"calm, dark, dense","target_routes":["/agents","/lab"]}')"
brief_id="$(printf '%s' "${brief}" | json '["id"]')"
code="$(curl -s -o /dev/null -w '%{http_code}' -X POST "${API_URL}/api/v1/creative/briefs/${brief_id}/approve" \
  -H "authorization: Bearer ${token_a}")"
[ "${code}" = "422" ] || fail "expected 422 approving a brief without QA, got ${code}"
curl -fsS -X POST "${API_URL}/api/v1/creative/briefs/${brief_id}/qa" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"desktop_overflow":false,"mobile_overflow":false,"console_errors":0,"http_errors":0}' \
  | json '["passed"]' | grep -qx True || fail "QA did not pass with clean metrics"
approved="$(curl -fsS -X POST "${API_URL}/api/v1/creative/briefs/${brief_id}/approve" \
  -H "authorization: Bearer ${token_a}")"
printf '%s' "${approved}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["passed"] is True and d["stage"] == "approved", d
print("K17 brief -> 422 before QA -> QA pass -> approved OK")
'

echo "=== 8. K18: automations seed, run and pause ==="
autos="$(curl -fsS -H "authorization: Bearer ${token_a}" "${API_URL}/api/v1/automations")"
printf '%s' "${autos}" | python3 -c '
import json, sys
items = {a["name"]: a for a in json.load(sys.stdin)}
assert "daily-self-evolve" in items, items
assert items["daily-self-evolve"]["cron_expression"] == "0 3 * * *", items
print("K18 daily-self-evolve seeded OK")
'
auto_id="$(printf '%s' "${autos}" | python3 -c 'import json,sys;print([a["id"] for a in json.load(sys.stdin) if a["name"]=="daily-self-evolve"][0])')"
ran="$(curl -fsS -X POST "${API_URL}/api/v1/automations/${auto_id}/run" -H "authorization: Bearer ${token_a}")"
printf '%s' "${ran}" | python3 -c '
import json, sys
d = json.load(sys.stdin)
assert d["last_status"] in ("noop", "triggered"), d
assert d["last_run_at"], d
assert d["last_result"], d
print("K18 trigger OK (last_status=%s, last_result present)" % d["last_status"])
'
paused="$(curl -fsS -X PATCH "${API_URL}/api/v1/automations/${auto_id}" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' -d '{"enabled":false}')"
printf '%s' "${paused}" | python3 -c '
import json, sys
assert json.load(sys.stdin)["enabled"] is False
print("K18 pause OK")
'

echo "=== 9. K20: cross-repository impact with tenant isolation ==="
cross="$(curl -fsS -X POST "${API_URL}/api/v1/knowledge/cross-repo-impact" \
  -H "authorization: Bearer ${token_a}" -H 'content-type: application/json' \
  -d '{"symbol_or_package":"helper"}')"
printf '%s' "${cross}" | python3 -c '
import json, sys
items = json.load(sys.stdin)
assert any(i["repository_name"] == "fixture-repo" for i in items), items
assert any(n["name"] == "helper" for i in items for n in i["matching_nodes"]), items
print("K20 cross-repo impact OK")
'
cross_b="$(curl -fsS -X POST "${API_URL}/api/v1/knowledge/cross-repo-impact" \
  -H "authorization: Bearer ${token_b}" -H 'content-type: application/json' \
  -d '{"symbol_or_package":"helper"}')"
[ "${cross_b}" = "[]" ] || fail "tenant B must not see tenant A knowledge: ${cross_b}"
echo "K20 tenant isolation OK (other tenant sees [])"

echo "ALL K12-K20 POSTGRESQL END-TO-END CHECKS PASSED"
