import { describe, expect, it } from 'vitest';
import type { HerdrCliProfile } from '../../../shared/commandCenter';
import {
  answeringModelId,
  chatCliForModel,
  chatModelLabel,
  cliStateLabel,
  cliUnavailableReason,
  decodeChatModel,
  encodeChatModel,
  groupCliChoices,
  isOfferedChatModel,
  unresolvedModelLabel,
  type ChatCliChoice,
} from './composerCliChoices';

function cli(overrides: Partial<HerdrCliProfile> & Pick<HerdrCliProfile, 'id' | 'name'>): HerdrCliProfile {
  return {
    binary: overrides.id,
    supportTier: 'terminal_state_only',
    supportsSessionResume: false,
    recommendedVerticalIds: [],
    defaultCapabilities: [],
    notes: '',
    ...overrides,
  };
}

describe('the model that answers', () => {
  it('is Sonnet when Claude Code answers in a project and nothing else was picked', () => {
    expect(answeringModelId('auto', 'claude-code', 'p1')).toBe('claude:sonnet');
    expect(answeringModelId('', 'claude-code', 'p1')).toBe('claude:sonnet');
  });

  it('stays what was picked, and the configured one outside a project or without Claude Code', () => {
    expect(answeringModelId('claude:opus', 'claude-code', 'p1')).toBe('claude:opus');
    expect(answeringModelId('auto', 'claude-code', '')).toBe('auto');
    expect(answeringModelId('auto', '', 'p1')).toBe('auto');
  });
});

describe('composer CLI choices', () => {
  it('keeps installed CLIs selectable and puts the rest in their own group', () => {
    const catalog = [
      cli({ id: 'claude-code', name: 'Claude Code', binaryInstalledLocally: true }),
      cli({ id: 'gemini-cli', name: 'Gemini CLI', binaryInstalledLocally: false }),
      cli({ id: 'codex-cli', name: 'Codex CLI', binaryInstalledLocally: true }),
    ];

    const groups = groupCliChoices(catalog);

    expect(groups.installed.map((c) => c.id)).toEqual(['claude-code', 'codex-cli']);
    expect(groups.unavailable.map((c) => c.id)).toEqual(['gemini-cli']);
  });

  it('says installed, never ready, because sign-in is not probed', () => {
    const installed = cli({
      id: 'claude-code',
      name: 'Claude Code',
      binaryInstalledLocally: true,
      localVersion: '2.1.0',
      models: ['sonnet', 'opus'],
    });

    expect(cliStateLabel(installed)).toBe('Installed 2.1.0 · sign-in unverified · 2 models');
  });

  it('gives the reason and the binary to install for an unavailable CLI', () => {
    const missing = cli({ id: 'gemini-cli', name: 'Gemini CLI', binary: 'gemini' });

    expect(cliStateLabel(missing)).toBe('Not installed');
    expect(cliUnavailableReason(missing)).toBe(
      'Gemini CLI is not installed on this machine. Install the gemini binary to use it.',
    );
  });

  it('says "1 model" for one model and keeps two models plural', () => {
    const one = cli({
      id: 'claude-code',
      name: 'Claude Code',
      binaryInstalledLocally: true,
      models: ['sonnet'],
    });
    const two = cli({
      id: 'claude-code',
      name: 'Claude Code',
      binaryInstalledLocally: true,
      models: ['sonnet', 'opus'],
    });

    expect(cliStateLabel(one)).toMatch(/ 1 model$/);
    expect(cliStateLabel(two)).toMatch(/ 2 models$/);
  });
});

describe('chat model encoding', () => {
  const clis: ChatCliChoice[] = [
    { id: 'claude-code', label: 'Claude Code', available: true, models: ['opus', 'sonnet', 'haiku'], modelsOpen: false, efforts: ['low', 'high'] },
    { id: 'codex-cli', label: 'Codex CLI', available: true, models: ['gpt-5-codex'], modelsOpen: false, efforts: ['minimal', 'high'] },
    { id: 'opencode', label: 'OpenCode', available: true, models: [], modelsOpen: true, efforts: [] },
    { id: 'gemini-cli', label: 'Gemini CLI', available: false, models: [], modelsOpen: false, efforts: [] },
  ];
  const options = {
    models: [{ id: 'claude:opus' }, { id: 'anthropic/claude-sonnet-4' }],
    clis,
  };

  it('encodes and decodes the CLI prefix, keeping the provider slash', () => {
    expect(encodeChatModel('codex-cli', 'gpt-5-codex')).toBe('codex:gpt-5-codex');
    expect(encodeChatModel('opencode', '')).toBe('opencode:');
    expect(encodeChatModel('gemini-cli', 'gemini-2.5-pro')).toBe('gemini-2.5-pro');
    expect(decodeChatModel('opencode:anthropic/claude-sonnet-4')).toEqual({
      cliId: 'opencode',
      model: 'anthropic/claude-sonnet-4',
    });
    expect(decodeChatModel('anthropic/claude-sonnet-4')).toBeNull();
  });

  it('keeps saved CLI selections offered and drops stale ones', () => {
    expect(isOfferedChatModel('codex:gpt-5-codex', options)).toBe(true);
    expect(isOfferedChatModel('codex:', options)).toBe(true);
    expect(isOfferedChatModel('opencode:anything/at-all', options)).toBe(true, 'open list');
    expect(isOfferedChatModel('codex:retired-model', options)).toBe(false);
    expect(isOfferedChatModel('anthropic/claude-sonnet-4', options)).toBe(true, 'endpoint ids pass');
    expect(isOfferedChatModel('gone/model', options)).toBe(false);
    expect(isOfferedChatModel('codex:gpt-5-codex', null)).toBe(true, 'not loaded yet');
  });

  it('labels pill fallbacks and finds the CLI behind a selection', () => {
    expect(chatModelLabel('codex:gpt-5-codex', clis)).toBe('gpt-5-codex');
    expect(chatModelLabel('opencode:', clis)).toBe('OpenCode default');
    expect(chatCliForModel('claude:opus', clis)?.id).toBe('claude-code');
    expect(chatCliForModel('anthropic/claude-sonnet-4', clis)).toBeUndefined();
  });
});

describe('the model button before a model is known', () => {
  it('never reads "Model: Model"', () => {
    expect(unresolvedModelLabel(false)).toBe('Loading models…');
    expect(unresolvedModelLabel(true)).toBe('Choose a model');
  });
});
