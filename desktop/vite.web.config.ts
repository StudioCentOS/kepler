import { resolve } from 'node:path';
import { defineConfig } from 'vite';
import { privateOverlay } from './scripts/privateOverlay';
import { precompress } from './scripts/precompress';
import { rendererCspPlugin } from './scripts/rendererCsp';
import { translatedReact } from './scripts/translatedReact';

export default defineConfig({
  root: resolve(__dirname, 'src/renderer'),
  // A second instance with linked node_modules must not rewrite the dependencies under the first.
  cacheDir: process.env.KEPLER_VITE_CACHE_DIR || undefined,
  envDir: resolve(__dirname),
  plugins: [privateOverlay(__dirname), rendererCspPlugin(), translatedReact(__dirname), precompress(resolve(__dirname, 'out/web'))],
  server: {
    // Only this computer: `--host` opens it to the network when somebody asks for that.
    host: '127.0.0.1',
    port: 3000,
    // The page asks its own address for the API, as it does when the control plane serves it.
    proxy: { '/api': { target: process.env.KEPLER_CONTROL_PLANE_URL || 'http://127.0.0.1:8080', ws: true } },
  },
  build: {
    outDir: resolve(__dirname, 'out/web'),
    emptyOutDir: true,
    // One file: the rules keep the order they are written in, whichever page comes first.
    cssCodeSplit: false,
  },
});
