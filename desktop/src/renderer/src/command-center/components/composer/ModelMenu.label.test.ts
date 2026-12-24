import { describe, expect, it } from 'vitest';
import { cliModelLabel, openCodeParts, openCodeProviders } from './ModelMenuPanel';

describe('model labels in the menu', () => {
  it('writes the Claude Code families as names', () => {
    expect(cliModelLabel({ id: 'claude-code' }, 'sonnet')).toBe('Sonnet');
    expect(cliModelLabel({ id: 'claude-code' }, 'opus', [{ id: 'claude:opus', label: 'Claude Opus 5.6' }])).toBe('Opus 5.6');
  });

  it('leaves other CLIs model ids as they are', () => {
    expect(cliModelLabel({ id: 'codex-cli' }, 'gpt-5')).toBe('gpt-5');
    expect(cliModelLabel({ id: 'codex-cli' }, '')).toBe('Its own default');
  });

  it('shows an OpenCode model without its provider and says whose it is beside it', () => {
    expect(cliModelLabel({ id: 'opencode' }, 'opencode/deepseek-v4.1-flash-free')).toBe('deepseek-v4.1-flash-free');
    expect(openCodeParts('opencode/deepseek-v4.1-flash-free')).toEqual({ provider: 'Zen', model: 'deepseek-v4.1-flash-free' });
    expect(openCodeParts('openvidia/nvidia/nemotron-3-ultra-550b-a55b')).toEqual({
      provider: 'OpenVidia',
      model: 'nvidia/nemotron-3-ultra-550b-a55b',
    });
    expect(openCodeParts('openrouter-free/z-ai/glm-5.3:free').provider).toBe('OpenRouter');
    expect(openCodeParts('plain').provider).toBe('');
  });

  it('lists each provider of the OpenCode models once, in the order the list gives them', () => {
    expect(
      openCodeProviders(['opencode/a-free', 'opencode/b-free', 'tokenrouter/x/y:free', 'orcarouter/z-free', 'tokenrouter/q:free']),
    ).toEqual([
      { key: 'opencode', name: 'Zen' },
      { key: 'tokenrouter', name: 'TokenRouter' },
      { key: 'orcarouter', name: 'OrcaRouter' },
    ]);
    expect(openCodeProviders([])).toEqual([]);
  });
});
