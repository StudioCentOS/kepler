#!/bin/sh
# Tests scripts/release-stage.sh with a fake `circleci` that serves artifacts and a fake `gh` that records calls.
# Run: sh scripts/release-stage.test.sh
set -eu

here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT INT TERM

failures=0
check() {
  name="$1"
  shift
  if "$@"; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    failures=$((failures + 1))
  fi
}

# A repository with one commit and the tag v9.9.9.
repo="$work/repo"
git init -q "$repo"
git -C "$repo" -c user.name=t -c user.email=t@example.test commit -q --allow-empty -m one
git -C "$repo" tag v9.9.9
commit="$(git -C "$repo" rev-parse HEAD)"

# What the CircleCI job stores: two packages, the SBOM, the sums and the build record.
artifacts="$work/artifacts/release"
mkdir -p "$artifacts"
echo app >"$artifacts/Kepler-9.9.9-linux-x86_64.AppImage"
echo deb >"$artifacts/kepler_9.9.9_amd64.deb"
echo '{}' >"$artifacts/kepler-sbom.spdx.json"
(cd "$artifacts" && sha256sum Kepler-9.9.9-linux-x86_64.AppImage kepler_9.9.9_amd64.deb >SHA256SUMS)
printf 'v9.9.9\n%s\n' "$commit" >"$artifacts/BUILD"

bin="$work/bin"
mkdir -p "$bin"
cat >"$bin/circleci" <<EOF
#!/bin/sh
# circleci artifact <job> --output <dir>
cp -R "$work/artifacts" "\$4/"
EOF
cat >"$bin/gh" <<EOF
#!/bin/sh
echo "\$*" >>"$work/gh.log"
for f in "\$@"; do case "\$f" in */SHA256SUMS) cp "\$f" "$work/sums-staged" ;; esac; done
[ "\$2" = view ] && exit 1
exit 0
EOF
# Stands in for scripts/arch-package.sh, which needs makepkg.
cat >"$bin/arch-package" <<EOF
#!/bin/sh
[ ! -e "$work/no-arch" ] || exit 1
cp "\$1" "\$2/kepler-9.9.9-1-x86_64.pkg.tar.zst"
EOF
chmod +x "$bin/circleci" "$bin/gh" "$bin/arch-package"

fails() {
  if "$@"; then return 1; fi
}

stage() {
  (cd "$repo" && PATH="$bin:$PATH" XDG_CACHE_HOME="$work/cache" KEPLER_ARCH_PACKAGE_BIN="$bin/arch-package" sh "$here/release-stage.sh" "$@") >"$work/out" 2>&1
}
mkdir -p "$work/cache"

check "stages a matching build as a draft" stage v9.9.9 job-1
check "the draft is created on the tag, verified, with all five files" \
  grep -q "release create v9.9.9 .*Kepler-9.9.9-linux-x86_64.AppImage .*kepler_9.9.9_amd64.deb .*kepler-9.9.9-1-x86_64.pkg.tar.zst .*SHA256SUMS .*kepler-sbom.spdx.json .*--draft --verify-tag" "$work/gh.log"

check "the sums list the Arch package too" grep -q " kepler-9.9.9-1-x86_64.pkg.tar.zst\$" "$work/sums-staged"

: >"$work/gh.log"
touch "$work/no-arch"
check "refuses to stage without the Arch package" fails stage v9.9.9 job-1
check "and stages nothing then" test ! -s "$work/gh.log"
rm "$work/no-arch"

: >"$work/gh.log"
echo tampered >"$artifacts/kepler_9.9.9_amd64.deb"
check "refuses a package that does not match SHA256SUMS" fails stage v9.9.9 job-1
check "and stages nothing" test ! -s "$work/gh.log"
check "because of the sums" grep -q "does not match SHA256SUMS" "$work/out"
echo deb >"$artifacts/kepler_9.9.9_amd64.deb"

printf 'v9.9.9\n%s\n' 0000000000000000000000000000000000000000 >"$artifacts/BUILD"
check "refuses a build of another commit" fails stage v9.9.9 job-1
check "because of the commit" grep -q "built commit 0000" "$work/out"
printf 'v9.9.9\n%s\n' "$commit" >"$artifacts/BUILD"

check "refuses a tag that does not exist" fails stage v9.9.8 job-1
check "because of the tag" grep -q "no tag v9.9.8" "$work/out"
check "refuses a call without a job" fails stage v9.9.9
check "the build passes again once restored" stage v9.9.9 job-1

[ "$failures" -eq 0 ] || { echo "$failures check(s) failed"; exit 1; }
echo "release-stage: all checks passed"
