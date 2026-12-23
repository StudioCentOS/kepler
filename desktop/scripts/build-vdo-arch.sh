#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
root=$PWD
if [[ $(uname -m) != x86_64 ]]; then
  printf '%s\n' 'Kepler AppImage packaging currently requires x86_64.' >&2
  exit 1
fi

export PATH="$root/node_modules/.bin:$PATH"
export KEPLER_RELEASE=0
export KEPLER_APP_ID=dev.kepler.desktop

npm run build:electron
package_version=$(node -p "require('./package.json').version")
image_name="Kepler-$package_version-linux-x86_64.AppImage"
electron-builder --linux AppImage --x64 --publish never \
  -c.linux.icon=resources/icon.png \
  -c.appImage.artifactName="$image_name"

../scripts/arch-package.sh "dist/$image_name" dist/arch
