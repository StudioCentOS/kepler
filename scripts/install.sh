#!/bin/sh
# Installs the Kepler desktop app from a GitHub release, without sudo.
#
#   curl -fsSL https://raw.githubusercontent.com/autcir/kepler/main/scripts/install.sh | sh
#
# It downloads the AppImage of the latest release (or KEPLER_VERSION), checks it against the
# release's SHA256SUMS, and puts it under ~/.local (or KEPLER_PREFIX). Nothing is written before
# the checksum matches. Linux on x86_64 only: that is what the release builds today.
#
# Environment: KEPLER_VERSION (for example 0.5.0), KEPLER_PREFIX (default ~/.local),
# KEPLER_RELEASE_URL (default https://github.com/autcir/kepler/releases, for mirrors and tests).
#
# The whole script is one function called on the last line, so a download cut short runs nothing.
set -eu

main() {
  repo_url="${KEPLER_RELEASE_URL:-https://github.com/autcir/kepler/releases}"
  prefix="${KEPLER_PREFIX:-$HOME/.local}"

  [ "$(uname -s)" = "Linux" ] || fail "Kepler's release has Linux builds only (this is $(uname -s))."
  case "$(uname -m)" in
    x86_64 | amd64) ;;
    *) fail "Kepler's release has x86_64 builds only (this is $(uname -m))." ;;
  esac
  for tool in curl sha256sum; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool is needed and was not found."
  done

  version="${KEPLER_VERSION:-}"
  if [ -z "$version" ]; then
    # /releases/latest redirects to /releases/tag/vX.Y.Z.
    final="$(curl -fsSL -o /dev/null -w '%{url_effective}' "$repo_url/latest")" || fail "could not find the latest release."
    version="${final##*/v}"
  fi
  version="${version#v}"
  [ -n "$version" ] || fail "no release version found."

  asset="Kepler-$version-linux-x86_64.AppImage"
  base="$repo_url/download/v$version"
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT INT TERM

  say "Downloading Kepler $version"
  curl -fSL --progress-bar -o "$work/$asset" "$base/$asset" || fail "could not download $base/$asset"
  curl -fsSL -o "$work/SHA256SUMS" "$base/SHA256SUMS" || fail "could not download the checksums."

  expected="$(grep " $asset\$" "$work/SHA256SUMS" | cut -d ' ' -f 1)"
  [ -n "$expected" ] || fail "SHA256SUMS has no entry for $asset."
  actual="$(sha256sum "$work/$asset" | cut -d ' ' -f 1)"
  [ "$expected" = "$actual" ] || fail "checksum mismatch for $asset: expected $expected, got $actual. Nothing was installed."
  say "Checksum matches"

  mkdir -p "$prefix/opt/kepler" "$prefix/bin"
  install -m 755 "$work/$asset" "$prefix/opt/kepler/$asset"
  ln -sfn "$asset" "$prefix/opt/kepler/current"
  # A regular file is the launcher of scripts/install-desktop.sh, which starts `current` by itself and
  # reads this machine's settings first: keep it. Anything else under this name is not ours to replace.
  command="$prefix/bin/kepler-desktop"
  if [ -e "$command" ] && [ ! -L "$command" ]; then
    grep -q "opt/kepler" "$command" 2>/dev/null || fail "$command is another program. Move it, then run this again."
    grep -q "/current" "$command" || say "$command is an older launcher: update it with scripts/install-desktop.sh."
  else
    ln -sfn "$prefix/opt/kepler/current" "$command"
  fi

  say "Kepler $version installed. Start it with: kepler-desktop"
  case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) say "Add $prefix/bin to your PATH to find the command." ;;
  esac
  say "If the AppImage will not start for lack of FUSE, run: kepler-desktop --appimage-extract-and-run"
}

say() { printf '%s\n' "$*"; }
fail() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

main "$@"
