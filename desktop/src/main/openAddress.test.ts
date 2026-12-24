import { describe, expect, it } from 'vitest';
import { addressIn } from './openAddress';

describe('the page asked on the command line', () => {
  it('is the first address, and nothing else is one', () => {
    expect(addressIn(['kepler', '--flag', '#project=my%20app', '#board'])).toBe('#project=my%20app');
    for (const word of ['board', '#', "#a'b", '#a b', '#<script>', `#${'a'.repeat(201)}`]) expect(addressIn(['kepler', word])).toBe('');
    expect(addressIn(['#board'])).toBe('');
  });
});
