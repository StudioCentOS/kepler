#!/usr/bin/env bash
# Builds the Arch package of the desktop app from an AppImage that already exists.
#
#   scripts/arch-package.sh <Kepler-<version>-linux-x86_64.AppImage> <output directory>
#
# Nothing is compiled: makepkg wraps the AppImage with the launcher, the menu entry and the icon.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
image="$(realpath "${1:?name the AppImage}")"
out="$(mkdir -p "${2:?name the output directory}" && realpath "$2")"
name="$(basename "$image")"
version="${name#Kepler-}"
version="${version%-linux-x86_64.AppImage}"
if [[ "$name" == "$version" || -z "$version" ]]; then
  echo "arch-package: $name is not named Kepler-<version>-linux-x86_64.AppImage" >&2
  exit 1
fi
command -v makepkg >/dev/null || { echo "arch-package: makepkg is needed (Arch Linux)" >&2; exit 1; }

stage="$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/kepler-arch.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
cp "$image" "$stage/Kepler.AppImage"
cp "$root/scripts/kepler-desktop" "$root"/desktop/packaging/arch/{kepler.desktop,kepler.svg} "$stage/"
# A pkgver has no hyphen.
sed "s/@VERSION@/${version//-/_}/" "$root/desktop/packaging/arch/PKGBUILD.in" >"$stage/PKGBUILD"
cd "$stage"
mkdir built
makepkg -g >>PKGBUILD
PACKAGER="AutCir <autcir@users.noreply.github.com>" PKGDEST="$stage/built" PKGEXT=.pkg.tar.zst \
  makepkg --force --nodeps
# .BUILDINFO lists every package installed on this machine and its paths. pacman does not need it, and the
# package is public.
for package in "$stage"/built/*.pkg.tar.zst; do
  bsdtar --zstd -cf "$out/$(basename "$package")" --exclude .BUILDINFO "@$package"
done
