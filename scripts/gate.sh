#!/usr/bin/env bash
# gate: the local check that replaces paid CI minutes. Same commands as CI, run on this machine
# or on a free VPS, result recorded against the exact commit sha.
set -uo pipefail

CACHE="${GATE_CACHE:-$HOME/.cache/gate-locale}"
CONTEXT="${GATE_CONTEXT:-local-gate}"

die() { echo "gate: $*" >&2; exit 2; }
usage() {
  cat <<'EOF'
gate init [kepler|example]        copy a template to .gate (never overwrites)
gate run [--base REV] [--all] [--post] [--dry-run]
                                  run the steps whose paths changed against the base
gate status [REV]                 local result and GitHub status for a commit
gate merge PR                     merge only if local-gate is green for the PR head sha
gate doctor                       check the tools this needs
EOF
}

root() { git rev-parse --show-toplevel 2>/dev/null || die "not inside a git repository"; }

default_base() {
  local b
  b=$(awk -F'=' '/^base[[:space:]]*=/{gsub(/[[:space:]]/,"",$2);print $2}' "$1/.gate" 2>/dev/null | head -1)
  if [ -n "$b" ]; then echo "$b"; return; fi
  for c in origin/dev origin/main; do git rev-parse -q --verify "$c" >/dev/null && { echo "$c"; return; }; done
  die "no base: add 'base = origin/dev' to .gate"
}

repo_slug() { gh repo view --json nameWithOwner --jq .nameWithOwner 2>/dev/null; }

cmd_init() {
  local r t="${1:-example}"; r=$(root)
  local here; here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  [ -f "$here/templates/$t.gate" ] || die "no template '$t' (see $here/templates)"
  [ -e "$r/.gate" ] && die ".gate already exists, not overwriting"
  cp "$here/templates/$t.gate" "$r/.gate" && echo "wrote $r/.gate"
}

cmd_run() {
  local base="" all=0 post=0 dry=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --base) base="$2"; shift 2;;
      --all) all=1; shift;;
      --post) post=1; shift;;
      --dry-run) dry=1; shift;;
      *) die "unknown option $1";;
    esac
  done
  local r; r=$(root); cd "$r" || exit 2
  [ -f .gate ] || die "no .gate in $r (gate init)"
  [ -n "$base" ] || base=$(default_base "$r")
  if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    die "tracked files have uncommitted changes: the result is recorded against a commit, commit first"
  fi
  local sha mb; sha=$(git rev-parse HEAD); mb=$(git merge-base "$base" HEAD) || die "no merge base with $base"
  local files; files=$(git diff --name-only "$mb" HEAD)
  local n; n=$(printf '%s' "$files" | grep -c . || true)
  echo "gate: $(basename "$r") @ ${sha:0:8} vs $base ($n changed files)"

  while IFS= read -r line; do
    case "$line" in
      env\ *) line="${line#env }"; export "${line%%=*}=$(eval echo "${line#*=}")";;
    esac
  done < .gate

  local name slug logdir
  slug=$(basename "$r"); logdir="$CACHE/logs/$slug/${sha:0:12}"; mkdir -p "$logdir" "$CACHE/results"
  local steps_json="" failed=0 ran=0 skipped="" t0=$SECONDS
  local pattern cmd req
  while IFS= read -r line; do
    case "$line" in ''|\#*|base*|env\ *) continue;; esac
    name=$(awk -F' :: ' '{print $1}' <<<"$line" | xargs)
    pattern=$(awk -F' :: ' '{print $2}' <<<"$line" | xargs)
    cmd=$(awk -F' :: ' '{print $3}' <<<"$line")
    req=$(awk -F' :: ' '{print $4}' <<<"$line" | xargs)
    [ -n "$name" ] && [ -n "$cmd" ] || { echo "gate: bad line in .gate: $line" >&2; exit 2; }
    local hit=0
    if [ "$all" = 1 ] || [ "$pattern" = "." ] || [ "$pattern" = "*" ]; then hit=1
    elif printf '%s\n' "$files" | grep -Eq -- "$pattern"; then hit=1; fi
    if [ "$hit" = 0 ]; then skipped="$skipped $name"; echo "  skip  $name (no file matches $pattern)"; continue; fi
    local miss=""
    for v in ${req//,/ }; do [ -n "${!v:-}" ] || miss="$miss $v"; done
    if [ -n "$miss" ]; then
      echo "  FAIL  $name: needs$miss (a check that cannot run is not a pass)"
      failed=1; steps_json="$steps_json{\"name\":\"$name\",\"result\":\"unproven\",\"needs\":\"${miss# }\"},"; continue
    fi
    if [ "$dry" = 1 ]; then echo "  would run $name: $cmd"; continue; fi
    ran=$((ran+1)); local s0=$SECONDS rc
    echo "  run   $name ..."
    mkdir -p "$CACHE"
    (
      flock -w 3600 9 || exit 99
      if command -v systemd-run >/dev/null 2>&1 && [ "${GATE_NO_CGROUP:-0}" != 1 ]; then
        nice systemd-run --user --wait --pipe --collect -q -p MemoryMax="${GATE_MEM:-8G}" -p MemorySwapMax=512M \
          --working-directory="$r" --setenv=PATH="$PATH" --setenv=HOME="$HOME" \
          ${CARGO_BUILD_JOBS:+--setenv=CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS} ${CARGO_TARGET_DIR:+--setenv=CARGO_TARGET_DIR=$CARGO_TARGET_DIR} \
          bash -c "$cmd"
      else
        nice bash -c "$cmd"
      fi
    ) 9>"$CACHE/lock" >"$logdir/$name.log" 2>&1
    rc=$?
    local dt=$((SECONDS-s0))
    if [ $rc -eq 0 ]; then echo "  ok    $name (${dt}s)"; steps_json="$steps_json{\"name\":\"$name\",\"result\":\"pass\",\"seconds\":$dt},"
    else echo "  FAIL  $name (${dt}s, exit $rc), last lines of $logdir/$name.log:"; tail -n 8 "$logdir/$name.log" | sed 's/^/        /'
      failed=1; steps_json="$steps_json{\"name\":\"$name\",\"result\":\"fail\",\"exit\":$rc,\"seconds\":$dt},"; fi
  done < .gate

  [ "$dry" = 1 ] && exit 0
  local total=$((SECONDS-t0)) verdict=success
  [ $failed = 1 ] && verdict=failure
  [ $ran = 0 ] && [ $failed = 0 ] && echo "gate: nothing ran: no step matches the changed files. That is recorded as success with 0 steps."
  printf '{"repo":"%s","sha":"%s","base":"%s","verdict":"%s","ran":%d,"skipped":"%s","seconds":%d,"steps":[%s]}\n' \
    "$slug" "$sha" "$base" "$verdict" "$ran" "${skipped# }" "$total" "${steps_json%,}" >"$CACHE/results/$slug-$sha.json"
  echo "gate: $verdict, $ran step(s) in ${total}s, skipped:${skipped:- none}"
  if [ "$post" = 1 ]; then
    local repo; repo=$(repo_slug) || true; [ -n "$repo" ] || die "cannot read the GitHub repo name (gh auth?)"
    gh api "repos/$repo/statuses/$sha" -f state="$verdict" -f context="$CONTEXT" \
      -f description="ran $ran step(s) in ${total}s vs $base; skipped:${skipped:- none}" --silent && echo "gate: status $CONTEXT=$verdict posted on ${sha:0:8}"
  fi
  [ $failed = 0 ]
}

cmd_status() {
  local r rev sha slug; r=$(root); cd "$r"; rev="${1:-HEAD}"; sha=$(git rev-parse "$rev") || exit 2; slug=$(basename "$r")
  local f="$CACHE/results/$slug-$sha.json"
  if [ -f "$f" ]; then echo "local:  $(jq -r '"\(.verdict), \(.ran) step(s), \(.seconds)s, base \(.base)"' "$f")"; else echo "local:  no result for ${sha:0:8}"; fi
  local repo; repo=$(repo_slug) || true
  [ -n "$repo" ] && echo "github: $(gh api "repos/$repo/commits/$sha/statuses" --jq "[.[]|select(.context==\"$CONTEXT\")][0] | if . then \"\(.state) (\(.description))\" else \"no $CONTEXT status\" end")"
}

cmd_merge() {
  local pr="${1:-}"; [ -n "$pr" ] || die "gate merge PR"
  local repo sha; repo=$(repo_slug) || die "no gh"
  sha=$(gh pr view "$pr" --json headRefOid --jq .headRefOid) || exit 2
  local st; st=$(gh api "repos/$repo/commits/$sha/statuses" --jq "[.[]|select(.context==\"$CONTEXT\")][0].state // \"none\"")
  [ "$st" = success ] || die "no green $CONTEXT for ${sha:0:8} (found: $st). Run 'gate run --post' on that exact commit."
  # A check that really ran and failed blocks the merge. One that never started (0 steps) is the billing block, not the code.
  local id steps bad=0
  for id in $(gh api "repos/$repo/commits/$sha/check-runs" --jq '.check_runs[]|select(.conclusion=="failure")|.id'); do
    steps=$(gh api "repos/$repo/actions/jobs/$id" --jq '.steps|length' 2>/dev/null || echo 0)
    if [ "${steps:-0}" -gt 0 ]; then echo "gate: a CI job really failed (job $id, $steps steps): not merging"; bad=1; fi
  done
  [ $bad = 0 ] || exit 1
  echo "gate: $CONTEXT green on ${sha:0:8}, no real CI failure: merging #$pr"
  gh pr merge "$pr" --admin --merge
}

cmd_doctor() {
  local ok=1
  for c in git bash flock jq gh; do command -v "$c" >/dev/null && echo "ok    $c" || { echo "MISS  $c"; ok=0; }; done
  command -v systemd-run >/dev/null && echo "ok    systemd-run (memory limit per step)" || echo "info  no systemd-run: steps run with nice only"
  gh auth status >/dev/null 2>&1 && echo "ok    gh logged in" || { echo "MISS  gh not logged in (--post and merge need it)"; ok=0; }
  [ $ok = 1 ]
}

c="${1:-}"; shift || true
case "$c" in
  init) cmd_init "$@";; run) cmd_run "$@";; status) cmd_status "$@";; merge) cmd_merge "$@";; doctor) cmd_doctor;;
  ''|-h|--help|help) usage;; *) usage; exit 2;;
esac
