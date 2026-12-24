import { expect, test } from 'vitest';
import type { Project } from '../../../shared/commandCenter';
import type { AgentTerminal } from '../../../shared/terminals';
import type { AgentRow } from './agentStatus';
import { nowItems, terminalState } from './agentsNow';

const terminal = (id: string, extra: Partial<AgentTerminal> = {}): AgentTerminal =>
  ({ id, name: null, agent: 'claude-code', place: 'shop / 1', folder: '/work/shop', status: 'working', ...extra });

test('a terminal that asks something waits for the owner', () => {
  expect(['blocked', 'error', 'working', 'done', 'idle', null].map(terminalState)).toEqual(['needs_you', 'needs_you', 'working', 'done', 'idle', 'idle']);
});

test('agents of Kepler and terminals make one list that says where each one is', () => {
  const row: AgentRow = { key: 't', state: 'needs_you', name: 'Web', faceId: 'w', projectId: 'p', detail: 'Review: the page', at: '' };
  const items = nowItems([row], [terminal('t7', { name: 'release' }), terminal('server/t2'), terminal('t9', { place: null, folder: null })], [{ id: 'p', name: 'Shop' } as Project]);
  expect(items.map((item) => [item.title, item.where, item.state])).toEqual([
    ['Review: the page', 'Web, Shop', 'needs_you'],
    ['release', 'shop', 'working'],
    ['shop', 'server', 'working'],
    ['t9', 't9', 'working'],
  ]);
});
