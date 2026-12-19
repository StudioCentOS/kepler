import { beforeEach, expect, test, vi } from 'vitest';

const api = vi.hoisted(() => ({
  getProjectTeam: vi.fn(),
  getOrganisationAgents: vi.fn(),
  updateProjectTeam: vi.fn(async () => ({})),
  getProjects: vi.fn(),
  getBrainNotes: vi.fn(),
  createBrainNote: vi.fn(async () => ({})),
}));
vi.mock('./apiClient', async (orig) => ({ ...(await orig<typeof import('./apiClient')>()), api }));

const { runAction } = await import('./appActions');

const project = { id: 'p1', name: 'shop' } as never;

beforeEach(() => {
  Object.values(api).forEach((mock) => mock.mockClear());
});

test('the same note is not written twice when an answer is opened again', async () => {
  api.getBrainNotes.mockResolvedValue({
    agents: [{ id: 'a1', name: 'Security Engineering', role: 'worker' }],
    notes: [{ scope: 'agent', scopeId: 'a1', title: 'Open question' }],
  });
  const action = { do: 'add_note', project: 'shop', for: 'Security Engineering', title: 'open question', text: 'x' } as const;
  await runAction(action, [project], []);
  expect(api.createBrainNote).not.toHaveBeenCalled();

  api.getBrainNotes.mockResolvedValue({ agents: [{ id: 'a1', name: 'Security Engineering', role: 'worker' }], notes: [] });
  await runAction(action, [project], []);
  expect(api.createBrainNote).toHaveBeenCalledTimes(1);
});

test('a team change keeps the budget of agents that stay and gives new ones the default', async () => {
  api.getProjectTeam.mockResolvedValue({ members: [{ agent_id: 'qa', role: 'worker', vertical: '', budget_limit_cents: 1234 }] });
  api.getOrganisationAgents.mockResolvedValue({
    agents: [
      { id: 'lead', name: 'Orchestrator', enabled: true },
      { id: 'qa', name: 'QA', enabled: true },
      { id: 'be', name: 'Backend', enabled: true },
    ],
  });
  await runAction({ do: 'set_team', project: 'shop', agents: ['QA', 'Backend'] }, [project], []);
  const members = (api.updateProjectTeam.mock.calls[0] as unknown as [string, { members: Array<{ agent_id: string; budget_limit_cents: number | null }> }])[1].members;
  const budget = (id: string): number | null | undefined => members.find((member) => member.agent_id === id)?.budget_limit_cents;
  expect(budget('qa')).toBe(1234);
  expect(budget('be')).toBe(5000);
  expect(budget('lead')).toBeNull();
});
