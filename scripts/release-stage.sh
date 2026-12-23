#!/bin/sh
# Stages a draft GitHub release from the packages the CircleCI `release` job built for a tag.
#
#   sh scripts/release-stage.sh v0.5.0 <circleci-job-id>
#
# The CircleCI job holds no GitHub token: it builds, checks and stores the packages as artifacts. This script
# runs on the maintainer's machine, where `circleci` and `gh` are already signed in. It downloads the
# artifacts, refuses them unless they were built from this tag's commit and match their SHA256SUMS, and puts
# them in a draft release. Publishing the draft stays a decision of the maintainer.
set -eu

tag="${1:-}"
job="${2:-}"
repo="${KEPLER_RELEASE_REPO:-autcir/kepler}"
circleci="${CIRCLECI_BIN:-circleci}"
arch_package="${KEPLER_ARCH_PACKAGE_BIN:-$(dirname "$0")/arch-package.sh}"

die() {
  echo "release-stage: $*" >&2
  exit 1
}

case "$tag" in
  v[0-9]*.[0-9]*.[0-9]*) ;;
  *) die "usage: release-stage.sh v<major>.<minor>.<patch> <circleci-job-id>" ;;
esac
[ -n "$job" ] || die "name the CircleCI job that built $tag"
version="${tag#v}"

commit="$(git rev-parse --verify --quiet "refs/tags/$tag^{commit}")" || die "no tag $tag here: git fetch --tags first"

work="$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/kepler-release-stage.XXXXXX")"
trap 'rm -rf "$work"' EXIT INT TERM

"$circleci" artifact "$job" --output "$work" >/dev/null || die "could not download the artifacts of job $job"
dir="$(dirname "$(find "$work" -name SHA256SUMS -type f | head -n 1)")"
[ -f "$dir/SHA256SUMS" ] || die "job $job stored no SHA256SUMS"

built_tag="$(sed -n 1p "$dir/BUILD" 2>/dev/null || true)"
built_commit="$(sed -n 2p "$dir/BUILD" 2>/dev/null || true)"
[ "$built_tag" = "$tag" ] || die "job $job built '$built_tag', not $tag"
[ "$built_commit" = "$commit" ] || die "job $job built commit $built_commit, but $tag is $commit"

appimage="Kepler-$version-linux-x86_64.AppImage"
deb="kepler_${version}_amd64.deb"
for file in "$appimage" "$deb" kepler-sbom.spdx.json; do
  [ -s "$dir/$file" ] || die "job $job did not store $file"
done
(cd "$dir" && sha256sum -c --strict --quiet SHA256SUMS) || die "a package does not match SHA256SUMS"
for file in "$appimage" "$deb"; do
  grep -q " $file\$" "$dir/SHA256SUMS" || die "SHA256SUMS does not list $file"
done

# The Arch package wraps the AppImage just checked. The CI image has no makepkg, so it is made here.
arch="kepler-$version-1-x86_64.pkg.tar.zst"
"$arch_package" "$dir/$appimage" "$dir" || die "could not build the Arch package"
[ -s "$dir/$arch" ] || die "makepkg did not write $arch"
(cd "$dir" && sha256sum "$arch" >> SHA256SUMS)

files="$dir/$appimage $dir/$deb $dir/$arch $dir/SHA256SUMS $dir/kepler-sbom.spdx.json"
if gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then
  # shellcheck disable=SC2086
  gh release upload "$tag" $files --repo "$repo" --clobber
else
  notes="Linux packages built from \`$commit\` by the CircleCI release job $job. Check a download with SHA256SUMS."
  # shellcheck disable=SC2086
  gh release create "$tag" $files --repo "$repo" --draft --verify-tag --title "Kepler $version" --notes "$notes"
fi
echo "release-stage: draft $tag staged with $appimage, $deb, $arch, SHA256SUMS and the SBOM"
