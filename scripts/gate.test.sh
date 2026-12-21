#!/usr/bin/env bash
# Self-test: builds a throwaway repo and proves the gate selects, skips, fails and refuses as it says.
set -uo pipefail
GATE="$(cd "$(dirname "$0")" && pwd)/gate.sh"
T=$(mktemp -d "${TMPDIR:-/tmp}/gate-selftest-XXXXXX"); export GATE_CACHE="$T/cache" GATE_NO_CGROUP=1
trap 'rm -rf "$T"' EXIT
cd "$T" && git init -q -b main r && cd r && git config user.email t@example.test && git config user.name t
mkdir ui api && echo a >ui/a && echo b >api/b
cat >.gate <<'G'
base = origin/main
ui    :: ^ui/  :: test -f ui/a && echo ui-ran
api   :: ^api/ :: test -f api/b && echo api-ran
needs :: ^api/ :: echo should-not-run :: GATE_TEST_NEEDS_THIS
G
git add -A && git commit -qm base && git update-ref refs/remotes/origin/main HEAD
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }

echo a2 >ui/a && git commit -qam "ui change"
out=$("$GATE" run 2>&1); rc=$?
[ $rc = 0 ] && echo "$out" | grep -q "ok    ui" && echo "$out" | grep -q "skip  api" && ok "runs only the step whose files changed, reports the skipped one" || { bad "selects by path"; echo "$out"; }

echo b2 >api/b && git commit -qam "api change"
out=$("$GATE" run 2>&1); rc=$?
[ $rc != 0 ] && echo "$out" | grep -q "needs GATE_TEST_NEEDS_THIS" && ok "a step with a missing env var fails, it is not skipped silently" || { bad "missing env"; echo "$out"; }

GATE_TEST_NEEDS_THIS=1 "$GATE" run >/dev/null 2>&1 && ok "passes when the needed variable is set" || bad "passes with env"

echo x >>ui/a; out=$("$GATE" run 2>&1); rc=$?
[ $rc = 2 ] && echo "$out" | grep -q "uncommitted" && ok "refuses a dirty tree: the result belongs to a commit" || { bad "dirty tree"; echo "$out"; }
git checkout -q ui/a

sed -i 's/test -f ui\/a \&\& echo ui-ran/false/' .gate && git commit -qam "break ui step" && echo a3 >ui/a && git commit -qam "ui again"
"$GATE" run >/dev/null 2>&1; [ $? != 0 ] && ok "a failing command makes the gate fail" || bad "failing command"
sha=$(git rev-parse HEAD); [ "$(jq -r .verdict "$GATE_CACHE"/results/*-"$sha".json)" = failure ] && ok "the failure is recorded against the commit sha" || bad "record"
exit $fail
