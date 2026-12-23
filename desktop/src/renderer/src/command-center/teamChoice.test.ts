import { expect, test } from 'vitest';
import { teamMembers } from './teamChoice';

const agents = [
  { id: 'l', name: 'Orchestrator', runtime: 'opencode', enabled: true },
  { id: 'b', name: 'Backend Engineering', runtime: 'opencode', enabled: true },
  { id: 'r', name: 'Code Review', runtime: 'opencode', enabled: true },
];

test('the roster has one lead, the ticked workers and the reviewer only once', () => {
  const members = teamMembers({ leadId: 'l', workerIds: ['b', 'r', 'l'], reviewerId: 'r' }, agents, [
    { id: 'v02-backend', name: 'Backend Engineering' } as never,
  ]);

  expect(members.map((m) => [m.agent_id, m.role, m.vertical])).toEqual([
    ['l', 'coordinator', ''],
    ['b', 'worker', 'v02-backend'],
    ['r', 'reviewer', ''],
  ]);
});

test('a saved team keeps its monitor and the budgets it had', () => {
  const before = [
    { agent_id: 'b', role: 'worker', vertical: '', budget_limit_cents: 500 },
    { agent_id: 'm', role: 'monitor', vertical: '', budget_limit_cents: 200 },
  ] as never;
  const members = teamMembers({ leadId: 'l', workerIds: ['b', 'm'], reviewerId: 'r' }, agents, [], before);

  expect(members.map((m) => [m.agent_id, m.role, m.budget_limit_cents])).toEqual([
    ['l', 'coordinator', null],
    ['b', 'worker', 500],
    ['m', 'monitor', 200],
    ['r', 'reviewer', null],
  ]);
});
