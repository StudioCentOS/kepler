import { expect, it } from 'vitest';
import { columnsOf, shortPart, trail } from './codeMap';

const part = (path: string) => ({ path, files: 1, lines: 1, tests: 0, opens: false });
const link = (from: string, to: string, files = 1) => ({ from, to, files });

it('puts what everybody uses on the right', () => {
  const columns = columnsOf([part('app'), part('api'), part('store')], [link('app', 'api'), link('api', 'store'), link('app', 'store')]);
  expect([...columns]).toEqual([['app', 0], ['api', 1], ['store', 2]]);
});

it('ends when two parts, or a ring of parts, use each other', () => {
  const two = columnsOf([part('a'), part('b')], [link('a', 'b', 5), link('b', 'a', 1)]);
  expect([two.get('a'), two.get('b')]).toEqual([0, 1]);
  const ring = columnsOf([part('a'), part('b'), part('c')], [link('a', 'b'), link('b', 'c'), link('c', 'a')]);
  expect(ring.size).toBe(3);
});

it('never makes more columns than fit', () => {
  const names = ['a', 'b', 'c', 'd', 'e', 'f', 'g'];
  const columns = columnsOf(names.map(part), names.slice(1).map((name, i) => link(names[i], name)));
  expect(Math.max(...columns.values())).toBe(3);
  expect(columns.get('a')).toBe(0);
});

it('cuts a long folder at its start', () => {
  expect(shortPart('desktop/src/renderer/src/command-center/components')).toBe('…command-center/components');
  expect(shortPart('')).toBe('Top of the repository');
});

it('leads back from an open folder to every folder above it', () => {
  expect(trail('')).toHaveLength(1);
  expect(trail('crates/api').map((step) => step.path)).toEqual(['', 'crates', 'crates/api']);
});
