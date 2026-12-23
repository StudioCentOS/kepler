#!/usr/bin/env bash
# Installs the account that keeps the keys of your other servers. Run it once, with sudo:
#
#   sudo scripts/install-keys.sh PATH/TO/kepler-keys
#   sudo scripts/install-keys.sh --remove      takes the program and the rules away, never the keys
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
program=/usr/lib/kepler/kepler-keys
rules=/usr/share/polkit-1/actions/dev.kepler.keys.policy
store=/var/lib/kepler-keys

die() { echo "install-keys: $*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || die "run it with sudo"

if [ "${1:-}" = --remove ]; then
  rm -f "$program" "$rules"
  echo "Removed. The keys are still in $store."
  exit 0
fi

policy="$here/dev.kepler.keys.policy"
[ -f "$policy" ] || policy="$here/../crates/host/system/dev.kepler.keys.policy"
[ -f "${1:-}" ] && [ -f "$policy" ] || die "usage: install-keys.sh PATH/TO/kepler-keys"
for tool in pkexec ssh ssh-keygen ssh-keyscan useradd; do
  command -v "$tool" >/dev/null || die "$tool is missing"
done

if ! id kepler-keys >/dev/null 2>&1; then
  useradd --system --user-group --no-create-home --home-dir "$store" --shell /usr/bin/nologin kepler-keys
fi
install -d -o kepler-keys -g kepler-keys -m 0700 "$store"
install -D -o root -g root -m 0755 "$1" "$program"
install -D -o root -g root -m 0644 "$policy" "$rules"
echo "Done. Kepler can ask, and only you can say yes."
