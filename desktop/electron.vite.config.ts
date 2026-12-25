import { randomUUID } from 'node:crypto';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { defineConfig } from 'electron-vite';
import type { Plugin } from 'vite';
import { privateOverlay } from './scripts/privateOverlay';
import { rendererCspPlugin } from './scripts/rendererCsp';
import { translatedReact } from './scripts/translatedReact';

const { appId } = createRequire(resolve(__dirname, 'package.json'))('./scripts/buildConfig.cjs') as { appId: string };

// A new id for every build, compiled into the main process and written to out/main/build-id, which electron-builder
// installs beside app.asar as Resources/build-id. The running app compares the two to offer Restart to update
// (src/main/bundle.ts).
const buildId = randomUUID();
const buildIdFile: Plugin = {
  name: 'kepler-build-id',
  generateBundle() {
    this.emitFile({ type: 'asset', fileName: 'build-id', source: buildId });
  },
};

// electron-vite leaves its builds unminified. A production build minifies main, preload and renderer and writes source
// maps beside them in out/ to read a stack trace with; electron-builder leaves the maps out of app.asar. `pnpm dev`
// stays unminified.
export default defineConfig(({ command }) => {
  const release = command === 'build';
  const shipped = { minify: release, sourcemap: release ? ('hidden' as const) : false };
  return {
    main: {
      plugins: [privateOverlay(__dirname), buildIdFile],
      // Windows files notifications under the app id (src/main/index.ts).
      define: { __KEPLER_APP_ID__: JSON.stringify(appId), __KEPLER_BUILD__: JSON.stringify(buildId) },
      build: {
        ...shipped,
        rollupOptions: {
          input: {
            index: resolve(__dirname, 'src/main/index.ts'),
          },
        },
      },
    },
    preload: { plugins: [privateOverlay(__dirname)], build: shipped },
    renderer: {
      envDir: resolve(__dirname),
      plugins: [privateOverlay(__dirname), rendererCspPlugin(), translatedReact(__dirname)],
      build: shipped,
    },
  };
});
