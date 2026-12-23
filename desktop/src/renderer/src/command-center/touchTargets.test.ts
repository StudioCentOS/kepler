import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const read = (name: string): string => readFileSync(new URL(name, import.meta.url), 'utf8');

describe('buttons under a thumb', () => {
  it('are at least 44 pixels on a phone, in every sheet that sizes them', () => {
    const calm = read('./calm.css');
    const block = calm.slice(calm.indexOf('/* Under a thumb'), calm.indexOf('/* Half a screen'));
    expect(block).toContain('.ag-icon-btn');
    expect(block).not.toMatch(/(?<!max-)(height|width): \d+px/);
    for (const name of ['./views/brainVault.css', './views/whiteboard.css', './views/hyperBoard.css']) {
      const sheet = read(name);
      const phone = [...sheet.matchAll(/@media \(max-width: 7\d\dpx\) \{\n([\s\S]*?)\n\}/g)].map((m) => m[1]).join('\n');
      expect(phone, name).toContain('var(--cc-touch-min)');
      expect(phone, name).not.toMatch(/button[^{]*\{[^}]*height: 3\dpx/);
    }
  });
});
