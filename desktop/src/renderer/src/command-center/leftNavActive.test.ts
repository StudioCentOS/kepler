import { describe, expect, it } from 'vitest';
import { isLeftNavActive, type LeftNavState } from './leftNavActive';

const IDS = ['inbox', 'automations', 'board', 'brain', 'plugins', 'orchestrator', 'cloud'] as const;
const lit = (state: LeftNavState): string[] => IDS.filter((id) => isLeftNavActive(id, state));

describe('left navigation highlight', () => {
  it('lights only the Task board after the Market was open', () => {
    expect(lit({ activeView: 'plugins', centerMode: 'board', orchestratorOpen: false })).toEqual(['board']);
  });

  it('lights only Automations after the Market was open', () => {
    expect(lit({ activeView: 'plugins', centerMode: 'automations', orchestratorOpen: false })).toEqual(['automations']);
  });

  it('lights the Inbox alone, though the Automations view draws it', () => {
    const state = { activeView: 'automations', centerMode: 'automations', orchestratorOpen: false };
    expect(lit({ ...state, inboxOpen: true })).toEqual(['inbox']);
    expect(lit({ ...state, inboxOpen: false })).toEqual(['automations']);
    expect(lit({ activeView: 'mission_control', centerMode: 'agent_thread', orchestratorOpen: false, inboxOpen: true })).not.toContain('inbox');
  });

  it('lights the Market on its own page', () => {
    expect(lit({ activeView: 'plugins', centerMode: 'plugins', orchestratorOpen: false })).toEqual(['plugins']);
  });

  it('lights Cloud and nothing else on the cloud view', () => {
    expect(lit({ activeView: 'cloud', centerMode: 'plugins', orchestratorOpen: false })).toEqual(['cloud']);
  });

  it('lights Brain on its own view', () => {
    expect(lit({ activeView: 'brain', centerMode: 'agent_thread', orchestratorOpen: false })).toEqual(['brain']);
  });
});
