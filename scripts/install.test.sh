#!/bin/sh
# Tests scripts/install.sh against a fake release served from a temporary directory.
# Run: sh scripts/install.test.sh
set -eu

here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
server_pid=""
cleanup() {
  [ -n "$server_pid" ] && kill "$server_pid" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT INT TERM

failures=0
check() {
  # check "name" command...: the command must succeed.
  name="$1"
  shift
  if "$@"; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

# A fake release 9.9.9: the "AppImage" is a script that prints a word.
release="$work/site/download/v9.9.9"
mkdir -p "$release"
printf '#!/bin/sh\necho kepler-fake-app\n' >"$release/Kepler-9.9.9-linux-x86_64.AppImage"
(cd "$release" && sha256sum Kepler-9.9.9-linux-x86_64.AppImage >SHA256SUMS)

port=$((20000 + $$ % 20000))
(cd "$work/site" && exec python3 -m http.server "$port" --bind 127.0.0.1 >/dev/null 2>&1) &
server_pid=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do
  curl -fs -o /dev/null "http://127.0.0.1:$port/download/v9.9.9/SHA256SUMS" && break
  sleep 0.3
done

run_install() {
  # run_install prefix: installs the fake release into that prefix, quietly.
  KEPLER_VERSION=9.9.9 KEPLER_PREFIX="$1" KEPLER_RELEASE_URL="http://127.0.0.1:$port" \
    sh "$here/install.sh" >"$work/out.txt" 2>"$work/err.txt"
}

# 1. A good release installs, and the command it creates runs.
good="$work/good"
check "a good release installs" run_install "$good"
check "the command runs the installed app" test "$("$good/bin/kepler-desktop")" = "kepler-fake-app"

# The launcher of a source build stays, and starts the release it finds. Another program is not replaced.
kept="$work/kept"
mkdir -p "$kept/bin"
cp "$here/kepler-desktop" "$kept/bin/kepler-desktop"
check "a release installs beside the launcher" run_install "$kept"
check "the launcher is kept" cmp -s "$here/kepler-desktop" "$kept/bin/kepler-desktop"
check "the launcher starts the release" test "$(HOME="$kept" KEPLER_HOME="$kept/opt/kepler" GEMINI_API_KEY=x bash "$kept/bin/kepler-desktop")" = "kepler-fake-app"
other="$work/other"
mkdir -p "$other/bin"
printf 'another program\n' >"$other/bin/kepler-desktop"
check "another program is reported" sh -c "! KEPLER_VERSION=9.9.9 KEPLER_PREFIX='$other' KEPLER_RELEASE_URL='http://127.0.0.1:$port' sh '$here/install.sh' >/dev/null 2>&1"
check "another program is not replaced" grep -q "another program" "$other/bin/kepler-desktop"

# 2. A release whose file does not match its checksum installs nothing.
printf 'tampered\n' >>"$release/Kepler-9.9.9-linux-x86_64.AppImage"
bad="$work/bad"
check "a tampered file is refused" sh -c "! KEPLER_VERSION=9.9.9 KEPLER_PREFIX='$bad' KEPLER_RELEASE_URL='http://127.0.0.1:$port' sh '$here/install.sh' >/dev/null 2>&1"
check "a refused install writes nothing" test ! -e "$bad"
KEPLER_VERSION=9.9.9 KEPLER_PREFIX="$bad" KEPLER_RELEASE_URL="http://127.0.0.1:$port" sh "$here/install.sh" >/dev/null 2>"$work/refusal.txt" || true
check "the refusal says why" grep -q "checksum mismatch" "$work/refusal.txt"

# 3. A version that does not exist fails and writes nothing.
missing="$work/missing"
check "a missing release fails" sh -c "! KEPLER_VERSION=0.0.1 KEPLER_PREFIX='$missing' KEPLER_RELEASE_URL='http://127.0.0.1:$port' sh '$here/install.sh' >/dev/null 2>&1"
check "a failed download writes nothing" test ! -e "$missing"

if [ "$failures" -ne 0 ]; then
  echo "$failures check(s) failed"
  exit 1
fi
echo "install.sh: all checks passed"
