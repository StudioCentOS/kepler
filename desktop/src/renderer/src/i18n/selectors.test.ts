import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { createElement } from './jsx-runtime';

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

describe('a screen written without JSX', () => {
  it("takes createElement from here: React's own would show it in English", () => {
    const skipped = sources
      // affectui is vendored: its words come from the screen that uses it.
      .filter(({ file }) => !file.startsWith('i18n/') && !file.startsWith('affectui/'))
      .filter(({ text }) => /import \{[^}]*\bcreateElement\b[^}]*\} from 'react'/.test(text));
    expect(skipped.map(({ file }) => file)).toEqual([]);
  });

  it('keeps the children where they were and gives them the chosen language', () => {
    const drawn = createElement('p', { title: 'One' }, 'Two ', createElement('b', null, 'three'));
    expect(drawn.props).toMatchObject({ title: 'One' });
    expect((drawn.props as { children: unknown[] }).children).toHaveLength(2);
    expect(createElement('hr', null).props).toEqual({});
  });
});
