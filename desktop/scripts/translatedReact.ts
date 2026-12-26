// React for the interface, with the JSX runtime that shows it in the language of the person (src/renderer/src/i18n).
import { resolve } from 'node:path';
import react from '@vitejs/plugin-react';
import type { PluginOption } from 'vite';

const RUNTIME = 'kepler-i18n';

export function translatedReact(root: string): PluginOption {
  const folder = resolve(root, 'src/renderer/src/i18n');
  return [
    {
      name: RUNTIME,
      config: () => ({
        resolve: {
          alias: [
            { find: `${RUNTIME}/jsx-runtime`, replacement: resolve(folder, 'jsx-runtime.ts') },
            { find: `${RUNTIME}/jsx-dev-runtime`, replacement: resolve(folder, 'jsx-dev-runtime.ts') },
          ],
        },
      }),
    },
    react({ jsxImportSource: RUNTIME }),
  ];
}
