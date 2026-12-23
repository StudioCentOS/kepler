import { expect, it } from 'vitest';
import { spokenAnswer } from './spokenAnswer';

it('says the first two sentences and leaves the rest on the page', () => {
  expect(spokenAnswer('The tests pass. The work is saved. There is more to read.')).toBe('The tests pass. The work is saved.');
});

it('never says code, lists, tables, headings or addresses', () => {
  const answer = '## Result\n\nI fixed the **total**.\n\n```ts\nconst a = 1;\n```\n\n- one\n- two\n\n| a | b |\n\nSee [the page](https://example.com/x) or https://example.com.';
  expect(spokenAnswer(answer)).toBe('I fixed the total. See the page or');
});

it('says a name in backticks and skips a path', () => {
  expect(spokenAnswer('I changed `total` in `src/cart/sum.ts:12`. Look at docs/a/b.md today.')).toBe('I changed total in. Look at today.');
});

it('keeps a version number whole and says nothing when there is only code', () => {
  expect(spokenAnswer('Version 0.7.0 is ready. Go on.')).toBe('Version 0.7.0 is ready. Go on.');
  expect(spokenAnswer('```\nls\n```')).toBe('');
});

it('cuts a very long sentence at a word', () => {
  const said = spokenAnswer(`${'word '.repeat(200)}.`);
  expect(said.length).toBeLessThanOrEqual(281);
  expect(said.endsWith('word.')).toBe(true);
});
