#!/bin/sh
# Does the test of this commit prove its change? The commit names it in a line of its message:
#
#   Red-first: <package> <test target> <test name> [<commit>]
#
# With a commit at the end, the change on trial is the one of that commit, for a proof that CI could not give then.
# The test has to pass, then fail by itself with the sources of the commit before. A test that does not
# compile there, or that never ran, proves nothing and is refused. A commit without the line passes.
set -eu
cd "$(dirname "$0")/.."

names=$(git log -1 --format=%B | sed -n 's/^Red-first: *//p')
[ -n "$names" ] || { echo "This commit names no test to try."; exit 0; }
printf '%s\n' "$names" | grep -Eqx '[a-z0-9-]+ [a-z0-9_]+ [a-z0-9_]+( [0-9a-f]{7,40})?' || { echo "Not a package, a target and a test: $names"; exit 1; }
# shellcheck disable=SC2086 # three or four plain words, checked above
set -- $names
[ $# -le 4 ] || { echo "One Red-first line for each commit."; exit 1; }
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
