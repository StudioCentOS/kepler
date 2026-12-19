#!/usr/bin/env bash
# The local Orchestrator stack for the desktop app: a PostgreSQL container, kepler-api and a model.
#
# The control plane keeps the Orchestrator thread in Postgres and talks to an OpenAI-compatible
# endpoint. This is a local shortcut, not the final shape (decision 0006: the desktop starts the
# sidecar with a credential per launch). The credential is the one `start-local.sh` creates in the
# runtime directory at login: it is never written to disk, and the desktop launcher reads the same
# file, so the two cannot drift apart. `control-plane.env` carries only the address.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
conf_dir="$HOME/.config/KEPLER"
conf="$conf_dir/control-plane.env"
container="kepler-local-pg"
db_port=55440
api_port=18080
model="${KEPLER_MODEL:-nvidia/nemotron-3-ultra-550b-a55b}"
model_base="${KEPLER_MODEL_BASE_URL:-http://127.0.0.1:1919/v1}"

mkdir -p "$conf_dir"
if [[ ! -f "$conf" ]]; then
  umask 077
  printf 'KEPLER_CONTROL_PLANE_URL=http://127.0.0.1:%s\n' "$api_port" > "$conf"
  chmod 600 "$conf"
  echo "Address written in $conf (600)"
fi

# The same credential the API and the desktop launcher read: one file, created once per login.
runtime="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/kepler"
mkdir -p "$runtime"
chmod 700 "$runtime"
credential_file="$runtime/credential"
if [[ ! -s "$credential_file" ]]; then
  fresh="$(umask 077 && mktemp "$runtime/new.XXXXXX")"
  head -c 32 /dev/urandom | base64 >"$fresh"
  # `ln` is atomic: if the other service got there first, its credential wins.
  ln "$fresh" "$credential_file" 2>/dev/null || true
  rm -f "$fresh"
fi
# shellcheck disable=SC1090
. "$conf"
KEPLER_CONTROL_PLANE_URL="http://127.0.0.1:$api_port"
KEPLER_DESKTOP_CREDENTIAL="$(<"$credential_file")"
export KEPLER_CONTROL_PLANE_URL KEPLER_DESKTOP_CREDENTIAL

if ! docker ps --format '{{.Names}}' | grep -qx "$container"; then
  if docker ps -a --format '{{.Names}}' | grep -qx "$container"; then
    docker start "$container" >/dev/null
  else
    docker run -d --name "$container" \
      -e POSTGRES_USER=kepler -e POSTGRES_PASSWORD=kepler -e POSTGRES_DB=kepler \
      -p "127.0.0.1:$db_port:5432" postgres:16-alpine >/dev/null
  fi
fi
for _ in $(seq 1 60); do
  docker exec "$container" pg_isready -h 127.0.0.1 -U kepler >/dev/null 2>&1 && break
  sleep 1
done

if ! curl -fsS "http://127.0.0.1:$api_port/health" >/dev/null 2>&1; then
  binary="$root/target/debug/kepler-api"
  if [[ ! -x "$binary" ]]; then
    echo "Missing $binary: run 'cargo build -p kepler-control-plane --bin kepler-api' first." >&2
    exit 1
  fi
  # A transient unit, so the service does not live in a terminal tab.
  systemctl --user reset-failed kepler-orchestrator-local.service >/dev/null 2>&1 || true
  # The worker models used when an order says `model: auto`, tried in order when one stays silent. Override with KEPLER_WORKER_MODEL.
  worker="${KEPLER_WORKER_MODEL:-opencode/openvidia/moonshotai/kimi-k3.1-pro,opencode/openvidia/nvidia/nemotron-3-ultra-550b-a55b,opencode/openvidia/minimaxai/minimax-m3.1-flash}"
  systemd-run --user --unit kepler-orchestrator-local --collect \
    --setenv=KEPLER_WORKER_MODEL="$worker" \
    --setenv="PATH=$PATH" \
    --setenv="DATABASE_URL=postgres://kepler:kepler@127.0.0.1:$db_port/kepler" \
    --setenv="KEPLER_HOST=127.0.0.1" \
    --setenv="KEPLER_PORT=$api_port" \
    --setenv="KEPLER_DESKTOP_CREDENTIAL=$KEPLER_DESKTOP_CREDENTIAL" \
    --setenv="KEPLER_MODEL_BASE_URL=$model_base" \
    --setenv="KEPLER_MODEL=$model" \
    --setenv="KEPLER_ALLOW_EPHEMERAL_VAULT=1" \
    "$binary" >/dev/null
fi

for _ in $(seq 1 60); do
  curl -fsS "http://127.0.0.1:$api_port/health" >/dev/null 2>&1 && break
  sleep 1
done
curl -fsS "http://127.0.0.1:$api_port/health" >/dev/null || { echo "kepler-api does not answer on port $api_port" >&2; exit 1; }

if curl -fsS --max-time 3 "$model_base/models" >/dev/null 2>&1; then
  echo "Orchestrator ready: http://127.0.0.1:$api_port, model $model"
else
  echo "Orchestrator ready on port $api_port, but the model endpoint ($model_base) does not answer: sending will return 501." >&2
fi
