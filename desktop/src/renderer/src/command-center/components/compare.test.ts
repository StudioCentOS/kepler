import { describe, expect, it } from 'vitest';
import { freeOrderModels, orderModel, pickPair, shortModel, withModel } from './compare';

const ORDER = '---\nmodel: opencode/opencode/deepseek-v4.1-flash-free\nkind: file\nfiles:\n- NOTES.md\nverify: test -f NOTES.md\n---\nGOAL: a notes file.\nmodel: this line is the body and stays';

describe('comparing two models on one plan', () => {
  it('lists only the free models of an installed OpenCode, written the way an order names them', () => {
    const clis = [
      { id: 'opencode', label: 'OpenCode', available: true, models_open: false, efforts: [], models: ['opencode/a-free', 'opencode/b-free', 'opencode/paid', 'openrouter/c-free', 'opencode/a-free'] },
      { id: 'claude', label: 'Claude', available: true, models_open: false, efforts: [], models: ['sonnet-free'] },
    ];
    expect(freeOrderModels({ clis })).toEqual(['opencode/opencode/a-free', 'opencode/opencode/b-free']);
    expect(freeOrderModels({ clis: [{ ...clis[0]!, available: false }] })).toEqual([]);
  });

  it('reads and swaps the model in the front matter only, never in the body', () => {
    expect(orderModel(ORDER)).toBe('opencode/opencode/deepseek-v4.1-flash-free');
    const swapped = withModel(ORDER, 'opencode/opencode/x-free');
    expect(orderModel(swapped)).toBe('opencode/opencode/x-free');
    expect(swapped).toContain('model: this line is the body and stays');
    expect(swapped).toContain('verify: test -f NOTES.md');
    expect(swapped.endsWith('model: this line is the body and stays')).toBe(true);
  });

  it('adds the line when the order had none, and leaves text without front matter alone', () => {
    expect(orderModel(withModel('---\nkind: file\n---\nGOAL', 'opencode/opencode/x-free'))).toBe('opencode/opencode/x-free');
    expect(withModel('no front matter', 'm')).toBe('no front matter');
  });

  it('picks two different models, keeping the plan\'s own first', () => {
    const free = ['opencode/opencode/a-free', 'opencode/opencode/b-free', 'opencode/opencode/c-free'];
    expect(pickPair(free, 'opencode/opencode/b-free')).toEqual(['opencode/opencode/b-free', 'opencode/opencode/a-free']);
    expect(pickPair(free, 'opencode/opencode/unknown')).toEqual(['opencode/opencode/a-free', 'opencode/opencode/b-free']);
    expect(pickPair(['opencode/opencode/a-free'], undefined)).toBeNull();
    expect(pickPair([], undefined)).toBeNull();
  });

  it('shows the short name', () => {
    expect(shortModel('opencode/opencode/deepseek-v4.1-flash-free')).toBe('deepseek-v4.1-flash-free');
  });
});
