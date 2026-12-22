import { describe, expect, it } from 'vitest';
import { planAttempts } from './planAttempts';

const order = (file: string): string => `---\nmodel: auto\nfiles:\n- ${file}\nverify: true\n---\nGOAL: x.\n`;
const plan = (key: string, file: string, ...states: string[]) => ({ key, orders: [order(file)], states });

describe('tries of one job in a conversation', () => {
  it('counts a plan on the same files after a failure, and starts again after work that was accepted', () => {
    const found = planAttempts([plan('a', 'x', 'failed'), plan('b', 'y', 'done'), plan('c', 'x', 'done'), plan('d', 'x', 'running')]);
    expect(found.get('a')).toEqual({ number: 1, of: 2 });
    expect(found.get('c')).toEqual({ number: 2, of: 2 });
    expect(found.get('b')).toEqual({ number: 1, of: 1 });
    expect(found.get('d')).toEqual({ number: 1, of: 1 });
  });
});
