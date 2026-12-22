import { expect, it } from 'vitest';
import { shortPaths } from './ApprovalsInboxView';

it('reads a path in the home folder as ~ and sets it as code, without taking the full stop', () => {
  expect(shortPaths('It is kept in /home/ada/work/one-a. Kepler keeps it.')).toBe('It is kept in `~/work/one-a`. Kepler keeps it.');
  expect(shortPaths('/home/ada/a and /home/ada/b/c')).toBe('`~/a` and `~/b/c`');
  expect(shortPaths('No path here.')).toBe('No path here.');
});
