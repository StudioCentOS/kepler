#!/usr/bin/env bash
# Kepler on this machine: `start-local.sh api` or `start-local.sh ui`.
# Meant to be called by two systemd --user units, `kepler-api` and `kepler-ui`.
#
# No secret is written to disk: the database password is read from the container that owns it, and the
# credential shared by interface and API is created in XDG_RUNTIME_DIR (memory) at each login.
set -euo pipefail

root="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
container="${KEPLER_PG_CONTAINER:-kepler-local-pg}"
db_port="${KEPLER_PG_PORT:-55440}"
export PATH="$HOME/.local/share/mise/shims:$HOME/.local/bin:$HOME/.cargo/bin:/usr/local/bin:/usr/bin:$PATH"

runtime="${XDG_RUNTIME_DIR:?XDG_RUNTIME_DIR is not set}/kepler"
mkdir -p "$runtime"
chmod 700 "$runtime"
credential="$runtime/credential"
if [[ ! -s "$credential" ]]; then
  fresh="$(umask 077 && mktemp "$runtime/new.XXXXXX")"
  head -c 32 /dev/urandom | base64 >"$fresh"
  # `ln` is atomic: if the other service got there first, its credential wins.
  ln "$fresh" "$credential" 2>/dev/null || true
  rm -f "$fresh"
fi
KEPLER_DESKTOP_CREDENTIAL="$(<"$credential")"
export KEPLER_DESKTOP_CREDENTIAL

# Values that must survive a restart come from the machine's secret vault by name, never from a file of this
# repository. Without KEPLER_ENCRYPTION_KEY the control plane seals provider keys and cloud credentials with a
# throwaway key; without the VAPID pair every Web Push subscription stops working. A variable already set wins.
if command -v autcir-secrets >/dev/null 2>&1; then
  for name in KEPLER_ENCRYPTION_KEY KEPLER_VAPID_PRIVATE_KEY KEPLER_VAPID_PUBLIC_KEY; do
    if [[ -z "${!name:-}" ]]; then
      value="$(autcir-secrets get "$name" 2>/dev/null || true)"
      if [[ -n "$value" ]]; then
        export "$name=$value"
      fi
    fi
  done
fi
if [[ -z "${KEPLER_ENCRYPTION_KEY:-}" ]]; then
  echo "start-local: KEPLER_ENCRYPTION_KEY is not set; sealed secrets will not survive a restart" >&2
  # The server refuses to start without a vault key unless the instance says it is a throwaway.
  export KEPLER_ALLOW_EPHEMERAL_VAULT=1
fi
if [[ -z "${KEPLER_VAPID_PRIVATE_KEY:-}" ]]; then
  echo "start-local: KEPLER_VAPID_PRIVATE_KEY is not set; Web Push subscriptions will not survive a restart" >&2
fi

db_variable() {
  docker inspect "$container" --format '{{range .Config.Env}}{{println .}}{{end}}' | sed -n "s/^$1=//p"
}

case "${1:-}" in
  api)
    docker start "$container" >/dev/null
    user="$(db_variable POSTGRES_USER)"
    password="$(db_variable POSTGRES_PASSWORD)"
    export DATABASE_URL="postgres://${user:-postgres}:$password@127.0.0.1:$db_port/${KEPLER_PG_DATABASE:-kepler}"
    export KEPLER_HOST=127.0.0.1 KEPLER_PORT=18080
    export KEPLER_MODEL_BASE_URL="${KEPLER_MODEL_BASE_URL:-http://127.0.0.1:1919/v1}"
    export KEPLER_MODEL="${KEPLER_MODEL:-nvidia/nemotron-3-ultra-550b-a55b}"
    export KEPLER_WORKER_MODEL="${KEPLER_WORKER_MODEL:-opencode/openvidia/moonshotai/kimi-k3.1-pro,opencode/openvidia/nvidia/nemotron-3-ultra-550b-a55b,opencode/openvidia/minimaxai/minimax-m3.1-flash}"
    # The reviewer must not be the model that wrote the change.
    export KEPLER_REVIEW_MODEL="${KEPLER_REVIEW_MODEL:-opencode/openvidia/nvidia/nemotron-3-ultra-550b-a55b}"
    cd "$HOME"
    exec "$root/target/debug/kepler-api"
    ;;
  ui)
    # The Rust control plane serves the built web UI itself (R8.2): same binary
    # as `api`, on the UI port, with the static build from desktop/out/web.
    docker start "$container" >/dev/null
    user="$(db_variable POSTGRES_USER)"
    password="$(db_variable POSTGRES_PASSWORD)"
    export DATABASE_URL="postgres://${user:-postgres}:$password@127.0.0.1:$db_port/${KEPLER_PG_DATABASE:-kepler}"
    export KEPLER_HOST=127.0.0.1 KEPLER_PORT=3000
    export KEPLER_WEB_DIR="$root/desktop/out/web"
    export KEPLER_MODEL_BASE_URL="${KEPLER_MODEL_BASE_URL:-http://127.0.0.1:1919/v1}"
    export KEPLER_MODEL="${KEPLER_MODEL:-nvidia/nemotron-3-ultra-550b-a55b}"
    export KEPLER_WORKER_MODEL="${KEPLER_WORKER_MODEL:-opencode/openvidia/moonshotai/kimi-k3.1-pro,opencode/openvidia/nvidia/nemotron-3-ultra-550b-a55b,opencode/openvidia/minimaxai/minimax-m3.1-flash}"
    export KEPLER_REVIEW_MODEL="${KEPLER_REVIEW_MODEL:-opencode/openvidia/nvidia/nemotron-3-ultra-550b-a55b}"
    cd "$HOME"
    exec "$root/target/debug/kepler-api"
    ;;
  *)
    echo "usage: $0 api|ui" >&2
    exit 2
    ;;
esac
