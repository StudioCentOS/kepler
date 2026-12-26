#!/usr/bin/env bash
# Builds the landing into site/ with content-hashed asset names (Cloudflare caches static files at the edge).
set -euo pipefail
cd "$(dirname "$0")"
npx --no-install esbuild src/landing.ts --bundle --minify --format=esm --target=es2022 --outfile=dist/landing.js --log-level=warning
cat src/landing.css src/family-footer.css > dist/landing.css
J=$(sha256sum dist/landing.js | cut -c1-10); C=$(sha256sum dist/landing.css | cut -c1-10)
rm -rf site/landing site/index.html site/robots.txt site/sitemap.xml; mkdir -p site/landing/fonts
cp dist/landing.js "site/landing/landing.$J.js"; cp dist/landing.css "site/landing/landing.$C.css"
cp src/favicon.svg src/favicon.ico src/apple-touch-icon.png src/robots.txt src/sitemap.xml site/
cp src/logo.svg src/og.png src/favicon.svg site/landing/
cp ../docs/assets/run.webp ../docs/assets/run-latte.webp ../docs/assets/home.webp ../docs/assets/tour.gif site/landing/
cp ../desktop/src/renderer/src/assets/fonts/PlusJakartaSans.woff2 ../desktop/src/renderer/src/assets/fonts/JetBrainsMono.woff2 site/landing/fonts/
cp ../desktop/src/renderer/src/assets/fonts/PlusJakartaSans-OFL.txt ../desktop/src/renderer/src/assets/fonts/JetBrainsMono-OFL.txt site/landing/fonts/
sed -e "s#/landing/landing.js#/landing/landing.$J.js#" -e "s#/landing/landing.css#/landing/landing.$C.css#" -e "/<!-- family-footer.html -->/{r src/family-footer.html" -e "d}" src/index.html > site/index.html
# The orrery loads by itself after the page. Its bundle is committed: scene/build.sh makes it.
cp -r src/scene site/landing/scene; S=$(sha256sum src/scene/orrery.js | cut -c1-10)
mv site/landing/scene/orrery.js "site/landing/scene/orrery.$S.js"; sed -i "s#/landing/scene/orrery.js#/landing/scene/orrery.$S.js#" site/index.html
echo "js $J css $C scene $S"
