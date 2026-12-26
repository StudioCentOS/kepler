import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { brotliCompressSync, constants, gzipSync } from 'node:zlib';
import type { Plugin } from 'vite';

/** Writes FILE.br and FILE.gz beside every text file of the build. The server sends the one the browser takes and
 * spends no time compressing (`crates/control-plane/src/api/fallback.rs`). */
export function precompress(outDir: string): Plugin {
  return {
    name: 'kepler-precompress',
    apply: 'build',
    closeBundle() {
      const assets = join(outDir, 'assets');
      for (const name of readdirSync(assets)) {
        if (!/\.(js|mjs|css|svg|json|wasm)$/.test(name)) continue;
        const text = readFileSync(join(assets, name));
        if (text.length < 1024) continue;
        writeFileSync(join(assets, `${name}.br`), brotliCompressSync(text, { params: { [constants.BROTLI_PARAM_SIZE_HINT]: text.length } }));
        writeFileSync(join(assets, `${name}.gz`), gzipSync(text, { level: 9 }));
      }
    },
  };
}
