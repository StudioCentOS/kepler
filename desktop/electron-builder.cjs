// `pnpm build:mac` builds an Apple Silicon dmg and zip into dist/. It must run on a Mac. `pnpm build:win` builds an x64 NSIS
// installer, and `pnpm build:linux` an x64 AppImage, deb and rpm (the rpm needs rpmbuild). Windows and Linux builds are
// unsigned previews (docs/releasing.md).
// The app id and signing identity come from scripts/buildConfig.cjs.
const { existsSync, readFileSync, realpathSync } = require('node:fs');
const { dirname, join } = require('node:path');
const { appId } = require('./scripts/buildConfig.cjs');

// Only release builds set KEPLER_RELEASE=1: the release workflow (.github/workflows/release.yml), and scripts/release-mac.sh
// when it packages the signed Mac app. It gives electron-builder a GitHub
// Releases target, so the app carries app-update.yml and auto-updates (src/main/verifiedAppImageUpdate.ts on Linux), and dist/ gets the
// latest-mac.yml feed. Every other build has neither and never updates.
// The Windows and Linux previews ship unsigned with auto-update off: they have no publish target, because nothing would
// check who made an update (the feed's sha512 comes from the same release), so they carry no app-update.yml and never
// update themselves.
const release = process.env.KEPLER_RELEASE === '1';
const [owner, repo] = (process.env.KEPLER_RELEASE_REPO || process.env.GITHUB_REPOSITORY || 'autcir/kepler').split('/');
const github = { provider: 'github', owner, repo, releaseType: 'release' };
// One entry per extension: given both in one entry, electron-builder writes the Linux mime glob as "*.md,markdown".
const markdown = ['md', 'markdown'].map((ext) => ({ ext, name: 'Markdown document', mimeType: 'text/markdown', role: 'Editor' }));

/** The named packages and everything they depend on, as installed, resolved the way Node resolves them from `from`. */
function withDependencies(names, from = __dirname, found = new Set()) {
  for (const name of names) {
    if (found.has(name)) continue;
    let dir = from;
    while (!existsSync(join(dir, 'node_modules', name, 'package.json')) && dir !== dirname(dir)) dir = dirname(dir);
    const root = join(dir, 'node_modules', name);
    if (!existsSync(join(root, 'package.json'))) continue;
    found.add(name);
    const pkg = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));
    withDependencies(Object.keys({ ...pkg.dependencies, ...pkg.optionalDependencies }), realpathSync(root), found);
  }
  return found;
}
// electron-vite bundles the main process, preload and renderer, so the packages they import are already in out/. Main
// requires the update and Command Center backend dependencies at runtime, because electron-vite leaves dependencies external
// in main and preload. app.asar keeps it and what it depends on and leaves out every other production dependency.
const runtime = withDependencies(['express', '@babel/parser', 'node-pty']);
const bundled = [...withDependencies(Object.keys(require('./package.json').dependencies))].filter((name) => !runtime.has(name));

module.exports = {
  appId,
  productName: 'Kepler',
  directories: {
    output: 'dist',
    buildResources: 'resources',
  },
  files: [
    'out/**',
    '!out/vdo-tools{,/**/*}',
    // The build's source maps (electron.vite.config.ts) stay in out/ to read stack traces with, outside the app, and the
    // dependencies' maps stay out too.
    '!**/*.map',
    'resources/trayGlyph*.png',
    'resources/icon.png',
    'resources/vdo.png',
    'package.json',
    // pdfjs-dist's optional Node canvas. pdfjs runs bundled in the renderer and never loads it,
    // and its unsigned native .node would block notarization.
    '!node_modules/@napi-rs/canvas*{,/**/*}',
    `!node_modules/{${bundled.join(',')}}{,/**/*}`,
  ],
  // The licence texts, shown under Kepler › Acknowledgements (src/main/acknowledgements.ts lists the same files) and
  // checked by release.yml's Verify step.
  extraResources: [
    'LICENSE',
    'NOTICE',
    'THIRD_PARTY_NOTICES.md',
    'licenses/THIRD_PARTY_LICENSES.txt',
    'licenses/VDO_TERMINAL_LICENSES.txt',
    'licenses/LGPL-3.0.txt',
    'licenses/GPL-3.0.txt',
    'src/renderer/src/assets/fonts/Inter-OFL.txt',
    'src/renderer/src/assets/fonts/GeistMono-OFL.txt',
    'src/renderer/src/assets/fonts/PlusJakartaSans-OFL.txt',
    'src/renderer/src/assets/fonts/JetBrainsMono-OFL.txt',
  ].map((from) => ({ from, to: `licenses/${from.split('/').pop()}` }))
    // This build's id, outside app.asar so a running Kepler can see that another build replaced it (src/main/bundle.ts).
    .concat({ from: 'out/main/build-id', to: 'build-id' }, { from: 'out/vdo-tools', to: 'vdo-tools' }),
  // The Linux window icon and About panel (src/main/windows.ts appIcon). GTK draws About's icon from a real file, which it
  // can't read inside app.asar.
  asarUnpack: ['resources/icon.png', 'resources/vdo.png', 'node_modules/node-pty/**/*'],
  npmRebuild: false,

  afterPack: 'scripts/sign.cjs',
  publish: release ? github : null,
  mac: {
    target: [
      { target: 'dmg', arch: 'arm64' },
      { target: 'zip', arch: 'arm64' },
    ],
    category: 'public.app-category.productivity',
    artifactName: 'Kepler-${version}-${arch}-mac.${ext}',
    icon: 'resources/icon.icns',
    darkModeSupport: true,
    // afterPack signs with the configured identity and hardened runtime on Macs with that certificate, and
    // notarizes and staples the app when APPLE_API_KEY is set. Machines without it keep the ad-hoc development build.
    // electron-builder's own signing and notarization stay off: they run only when it signs, and sign.cjs does.
    // entitlements applies to the app and every nested executable: the hardened
    // runtime denies V8 its JIT code range without them, and they are not inherited.
    identity: null,
    hardenedRuntime: true,
    entitlements: 'resources/entitlements.mac.plist',
    entitlementsInherit: 'resources/entitlements.mac.plist',
    gatekeeperAssess: false,
    notarize: false,
    extendInfo: {
      // Show session notifications as alerts so Open and Snooze stay on screen.
      NSUserNotificationAlertStyle: 'alert',
      // Kepler Agent's mic. The hardened runtime also needs the audio-input entitlement.
      NSMicrophoneUsageDescription: 'Kepler uses the microphone only while you dictate to its assistant.',
      // Markdown files open in Kepler's Documents (main/markdownFiles.ts): Open With lists Kepler, and Get Info → Open
      // with → Change All makes it the default. The imported type covers Macs where no other app declares Markdown.
      CFBundleDocumentTypes: [{
        CFBundleTypeName: 'Markdown document',
        CFBundleTypeRole: 'Editor',
        LSHandlerRank: 'Default',
        LSItemContentTypes: ['net.daringfireball.markdown'],
        CFBundleTypeExtensions: ['md', 'markdown'],
      }],
      UTImportedTypeDeclarations: [{
        UTTypeIdentifier: 'net.daringfireball.markdown',
        UTTypeDescription: 'Markdown document',
        UTTypeConformsTo: ['public.plain-text'],
        UTTypeReferenceURL: 'https://daringfireball.net/projects/markdown/',
        UTTypeTagSpecification: { 'public.filename-extension': ['md', 'markdown'], 'public.mime-type': ['text/markdown'] },
      }],
    },
  },
  dmg: {
    artifactName: 'Kepler-${version}-${arch}.${ext}',
    title: 'Kepler',
  },
  win: {
    target: [{ target: 'nsis', arch: 'x64' }],
    icon: 'resources/icon.ico',
    fileAssociations: markdown,
    publish: null,
  },
  nsis: {
    artifactName: '${productName}-${version}-win-${arch}-setup.${ext}',
    shortcutName: 'Kepler',
  },
  linux: {
    target: [
      { target: 'AppImage', arch: 'x64' },
      { target: 'deb', arch: 'x64' },
      { target: 'rpm', arch: 'x64' },
    ],
    // Sized PNGs for the hicolor theme, which has no 1024x1024 folder, so icon.png alone leaves the launcher blank.
    icon: 'resources/icons',
    category: 'Office',
    synopsis: 'AI Engineering Command Center',
    maintainer: 'AutCir <autcir@users.noreply.github.com>',
    vendor: 'AutCir',
    fileAssociations: markdown,
    publish: null,
  },
  deb: {
    artifactName: 'kepler_${version}_${arch}.${ext}',
    // This list replaces electron-builder's own, which leaves out ALSA and GBM: Electron links both, and
    // without them the installed app does not start. Debian 13 and Ubuntu 24.04 renamed the package.
    depends: [
      'libgtk-3-0',
      'libnotify4',
      'libnss3',
      'libxss1',
      'libxtst6',
      'xdg-utils',
      'libatspi2.0-0',
      'libuuid1',
      'libsecret-1-0',
      'libgbm1',
      'libasound2t64 | libasound2',
    ],
  },
  rpm: { artifactName: 'kepler-${version}.${arch}.${ext}' },
  appImage: {
    artifactName: '${productName}-${version}-linux-${arch}.${ext}',
  },
};
