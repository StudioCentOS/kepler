#!/bin/sh
# Does the test of this commit prove its change? The commit names it in a line of its message:
#
#   Red-first: <package> <test target> <test name> [<commit>]
#
# More than one line is tried one after the other, and one that proves nothing fails them all.
# With a commit at the end, the change on trial is the one of that commit, for a proof that CI could not give then.
# The test has to pass, then fail by itself with the sources of the commit before. A test that does not
# compile there, or that never ran, proves nothing and is refused. A commit without the line passes.
set -eu
cd "$(dirname "$0")/.."

names=$(git log -1 --format=%B | sed -n 's/^Red-first: *//p')
[ -n "$names" ] || { echo "This commit names no test to try."; exit 0; }
if printf '%s\n' "$names" | grep -Eqvx '[a-z0-9-]+ [a-z0-9_]+ [a-z0-9_]+( [0-9a-f]{7,40})?'; then
  echo "Not a package, a target and a test: $names"
  exit 1
fi
# The shape alone, in seconds: the proof itself waits for the database tests.
[ "${1:-}" != --shape ] || { echo "Well formed."; exit 0; }
if [ $# -eq 0 ]; then
  # Each line in a process of its own, which puts the sources back before the next one.
  failed=0
  while read -r line; do
    # shellcheck disable=SC2086 # three or four plain words, checked above
    "./scripts/$(basename "$0")" $line </dev/null || failed=1
  done <<LINES
$names
LINES
  exit $failed
fi
change=${4:-HEAD}
# The routes that touch a folder of the machine answer only on a local server, and some tests call them.
export KEPLER_ALLOW_HOST_WORKSPACE=1

log=$(mktemp)
try() { cargo test --locked -p "$1" --test "$2" "$3" -- --exact --nocapture >"$log" 2>&1; }

try "$@" || { tail -n 40 "$log"; echo "Red with the change: $3"; exit 1; }
grep -q "1 passed" "$log" || { tail -n 5 "$log"; echo "The test did not run: $3"; exit 1; }

changed=$(git diff --name-only --diff-filter=M "$change^" "$change" -- 'crates/*/src/*')
[ -n "$changed" ] || { echo "The commit changes no source."; exit 1; }
printf '%s\n' "$changed" | xargs git checkout -q "$change^" --
trap 'printf "%s\n" "$changed" | xargs git checkout -q HEAD --' EXIT
if try "$@"; then echo "Green without the change: $3 proves nothing."; exit 1; fi
grep -q "1 failed" "$log" || { tail -n 40 "$log"; echo "Without the change the test does not even run: $3"; exit 1; }
grep -A3 "panicked at" "$log" | head -n 6
echo "Green with the change, red without it: $3"
