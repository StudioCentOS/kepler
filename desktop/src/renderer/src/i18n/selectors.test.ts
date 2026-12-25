import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const root = new URL('..', import.meta.url).pathname;
const sources = readdirSync(root, { recursive: true, encoding: 'utf8' })
  .filter((file) => /\.(css|tsx?)$/.test(file) && !file.includes('.test.'))
  .map((file) => ({ file, text: readFileSync(join(root, file), 'utf8') }));

describe('a control found by its name', () => {
  it('is found in every language: a selector on aria-label also asks for data-name', () => {
    const blind: string[] = [];
    for (const { file, text } of sources) {
      for (const [, , name] of text.matchAll(/\[aria-label=(['"])([^'"\]]+)\1\]/g)) {
        if (!new RegExp(`\\[data-name=(['"])${name}\\1\\]`).test(text)) blind.push(`${file}: ${name}`);
      }
    }
    expect(blind).toEqual([]);
  });
});
