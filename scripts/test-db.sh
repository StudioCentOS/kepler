#!/usr/bin/env bash
# Named, owned, disposable PostgreSQL for one session.
#
#   eval "$(scripts/test-db.sh start <session>)"   start; prints DATABASE_URL and KEPLER_TEST_DATABASE_URL
#   scripts/test-db.sh stop <session>              stop and remove one owned container and its owner file
#   scripts/test-db.sh cleanup                     remove every container owned by this user
#   scripts/test-db.sh list                        list session test databases with owner and session
#
# Containers are named kepler-test-pg-<owner>-<session>, carry kepler.test-db=true,
# kepler.owner and kepler.session labels, and write an owner file under ~/.cache/kepler/test-db/.
# Only containers carrying the label and matching the owner are ever removed.
set -euo pipefail

OWNER="${KEPLER_TEST_DB_OWNER:-$(id -un)}"
PREFIX="kepler-test-pg"
CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/kepler/test-db"
IMAGE="${KEPLER_TEST_DB_IMAGE:-postgres:16-alpine}"

die() { echo "test-db: $*" >&2; exit 1; }
usage() {
  sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
}

valid_name() {
  [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9_.-]*$ ]]
}

container_name() {
  local session="$1"
  valid_name "$session" || die "session name must match [A-Za-z0-9][A-Za-z0-9_.-]*"
  echo "${PREFIX}-${OWNER}-${session}"
}

owner_file_for() {
  echo "${CACHE_DIR}/$1.owner"
}

owner_label() {
  docker inspect -f '{{ index .Config.Labels "kepler.owner" }}' "$1" 2>/dev/null || true
}

test_db_label() {
  docker inspect -f '{{ index .Config.Labels "kepler.test-db" }}' "$1" 2>/dev/null || true
}

assert_owned() {
  local container="$1"
  docker inspect "$container" >/dev/null 2>&1 || return 1
  local flag owner
  flag="$(test_db_label "$container")"
  owner="$(owner_label "$container")"
  if [ "$flag" != "true" ] || [ "$owner" != "$OWNER" ]; then
    die "refusing to touch ${container}: test-db=${flag:-none}, owner=${owner:-none}, expected owner=${OWNER}"
  fi
}

start_db() {
  local session="${1:-}"
  [ -n "$session" ] || die "start needs a session name"
  local container
  container="$(container_name "$session")"
  local owner_file
  owner_file="$(owner_file_for "$container")"
  mkdir -p "$CACHE_DIR"

  if docker inspect "$container" >/dev/null 2>&1; then
    assert_owned "$container"
    docker rm -fv "$container" >/dev/null
  fi
  rm -f "$owner_file"

  docker run -d --name "$container" \
    --label kepler.test-db=true \
    --label "kepler.owner=${OWNER}" \
    --label "kepler.session=${session}" \
    --label "kepler.worktree=$(pwd)" \
    -e POSTGRES_USER=kepler -e POSTGRES_PASSWORD=kepler -e POSTGRES_DB=kepler \
    -p 127.0.0.1::5432 "$IMAGE" >/dev/null

  local port=""
  for _ in $(seq 1 90); do
    port="$(docker port "$container" 5432/tcp 2>/dev/null | head -1 | sed 's/.*://' || true)"
    if [ -n "$port" ] && docker exec "$container" pg_isready -h 127.0.0.1 -U kepler -d kepler >/dev/null 2>&1; then
      break
    fi
    if [ "$(docker inspect -f '{{.State.Running}}' "$container" 2>/dev/null || true)" != "true" ]; then
      docker logs "$container" >&2 || true
      die "postgres container stopped while starting ${container}"
    fi
    sleep 1
  done
  if [ -z "$port" ] || ! docker exec "$container" pg_isready -h 127.0.0.1 -U kepler -d kepler >/dev/null 2>&1; then
    docker logs "$container" >&2 || true
    die "postgres in ${container} did not become ready"
  fi

  local url="postgres://kepler:kepler@127.0.0.1:${port}/kepler"
  cat >"$owner_file" <<EOF
container=${container}
owner=${OWNER}
session=${session}
worktree=$(pwd)
created_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
port=${port}
url=${url}
EOF
  echo "export DATABASE_URL=${url}"
  echo "export KEPLER_TEST_DATABASE_URL=${url}"
  echo "export KEPLER_ALLOW_SIGNUP=true"
}

stop_db() {
  local session="${1:-}"
  [ -n "$session" ] || die "stop needs a session name"
  local container
  container="$(container_name "$session")"
  local owner_file
  owner_file="$(owner_file_for "$container")"
  if docker inspect "$container" >/dev/null 2>&1; then
    assert_owned "$container"
    docker rm -fv "$container" >/dev/null
  fi
  if [ -f "$owner_file" ]; then
    local recorded
    recorded="$(sed -n 's/^owner=//p' "$owner_file" | head -1)"
    [ "$recorded" = "$OWNER" ] || die "owner file ${owner_file} belongs to ${recorded:-unknown}, not ${OWNER}"
    rm -f "$owner_file"
  fi
  echo "removed ${container}"
}

cleanup_dbs() {
  local removed=0
  while IFS= read -r container; do
    [ -n "$container" ] || continue
    if assert_owned "$container"; then
      docker rm -fv "$container" >/dev/null
      rm -f "$(owner_file_for "$container")"
      echo "removed ${container}"
      removed=$((removed + 1))
    fi
  done < <(docker ps -a --filter "label=kepler.test-db=true" --filter "label=kepler.owner=${OWNER}" --format '{{.Names}}')
  if [ -d "$CACHE_DIR" ]; then
    while IFS= read -r owner_file; do
      [ -f "$owner_file" ] || continue
      local recorded container
      recorded="$(sed -n 's/^owner=//p' "$owner_file" | head -1)"
      container="$(sed -n 's/^container=//p' "$owner_file" | head -1)"
      [ "$recorded" = "$OWNER" ] || continue
      [ -n "$container" ] && docker inspect "$container" >/dev/null 2>&1 && continue
      rm -f "$owner_file"
      echo "removed stale owner file $(basename "$owner_file")"
    done < <(find "$CACHE_DIR" -maxdepth 1 -name '*.owner' -type f 2>/dev/null)
  fi
  echo "cleanup complete: ${removed} container(s)"
}

list_dbs() {
  docker ps -a --filter "label=kepler.test-db=true" \
    --format 'table {{.Names}}\t{{.Status}}\t{{.Label "kepler.owner"}}\t{{.Label "kepler.session"}}'
}

case "${1:-}" in
  start) shift; start_db "$@" ;;
  stop) shift; stop_db "$@" ;;
  cleanup) cleanup_dbs ;;
  list) list_dbs ;;
  -h|--help|help) usage ;;
  *) usage >&2; exit 2 ;;
esac
