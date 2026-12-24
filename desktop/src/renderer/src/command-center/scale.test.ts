import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, it } from 'vitest';

/** DESIGN.md: text, corners and spaces come from the shared scale, or a page drifts from the next one. */
const root = join(__dirname, '..');
const sheets = readdirSync(root, { recursive: true, encoding: 'utf8' }).filter((name) => name.endsWith('.css'));

const written = (rule: RegExp, wrong: (px: number) => boolean): string[] =>
  sheets.flatMap((name) =>
    [...readFileSync(join(root, name), 'utf8').matchAll(rule)]
      .filter((found) => !/calc|clamp|min\(|max\(/.test(found[0]) && [...found[0].matchAll(/(?<![\w.-])([\d.]+)px/g)].some((size) => wrong(Number(size[1]))))
      .map((found) => `${name}: ${found[0].trim()}`));

it('writes no size of text by hand', () => {
  expect(written(/(?<=[\s;{])font(-size)?:[^;}]+/g, (px) => px > 0)).toEqual([]);
});

it('writes no corner by hand', () => {
  expect(written(/(?<=[\s;{])border-radius:[^;}]+/g, (px) => px > 2)).toEqual([]);
});

it('keeps the spaces in steps of four', () => {
  expect(written(/(?<=[\s;{])(gap|padding|margin)(-[a-z-]+)?:[^;}]+/g, (px) => px > 2 && px % 4 !== 0)).toEqual([]);
});
