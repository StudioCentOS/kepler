import { beforeEach, expect, test, vi } from 'vitest';

const api = vi.hoisted(() => ({
  getProjectTeam: vi.fn(),
  getOrganisationAgents: vi.fn(),
  updateProjectTeam: vi.fn(async () => ({})),
  getProjects: vi.fn(),
  getBrainNotes: vi.fn(),
  createBrainNote: vi.fn(async () => ({})),
  getGoals: vi.fn(),
  getTasks: vi.fn(),
  createTask: vi.fn(async () => ({})),
  createGoal: vi.fn(async () => ({})),
  updateTask: vi.fn(async () => ({})),
  deleteTask: vi.fn(async () => ({})),
  getRuns: vi.fn(),
  getGovernorSummary: vi.fn(),
  getStorePlugins: vi.fn(),
  getStoreMcpServers: vi.fn(),
  updateAgent: vi.fn(async () => ({})),
  searchOfficialMarketplace: vi.fn(),
  installStorePlugin: vi.fn(async () => ({})),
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

test('a card is put on the board once, for the right agent and goal', async () => {
  api.getBrainNotes.mockResolvedValue({ agents: [{ id: 'a1', name: 'Security Engineering', role: 'worker' }], notes: [] });
  api.getGoals.mockResolvedValue({ goals: [{ id: 'g1', title: 'Ship safely' }] });
  api.getTasks.mockResolvedValue({ tasks: [{ projectId: 'p1', title: 'Other card' }] });
  const action = { do: 'add_task', project: 'shop', title: 'Block foreign origins', agent: 'security engineering', goal: 'ship safely', priority: 'high' } as const;
  await runAction(action, [project], []);
  expect(api.createTask).toHaveBeenCalledWith(
    expect.objectContaining({ projectId: 'p1', title: 'Block foreign origins', status: 'todo', priority: 'high', assigneeAgentId: 'a1', goalId: 'g1' }),
  );

  api.createTask.mockClear();
  api.getTasks.mockResolvedValue({ tasks: [{ projectId: 'p1', title: 'block foreign origins' }] });
  await runAction(action, [project], []);
  expect(api.createTask).not.toHaveBeenCalled();
});

test('a card for an agent or a goal that does not exist is refused, not guessed', async () => {
  api.getBrainNotes.mockResolvedValue({ agents: [], notes: [] });
  api.getGoals.mockResolvedValue({ goals: [] });
  api.getTasks.mockResolvedValue({ tasks: [] });
  await expect(runAction({ do: 'add_task', project: 'shop', title: 'x', agent: 'Nobody' }, [project], [])).rejects.toThrow('not in the team');
  await expect(runAction({ do: 'add_task', project: 'shop', title: 'x', goal: 'Missing' }, [project], [])).rejects.toThrow('no goal called');
  expect(api.createTask).not.toHaveBeenCalled();
});

test('a goal is written once', async () => {
  api.getGoals.mockResolvedValue({ goals: [{ id: 'g1', title: 'Ship safely' }] });
  await runAction({ do: 'add_goal', project: 'shop', title: 'ship safely' }, [project], []);
  expect(api.createGoal).not.toHaveBeenCalled();
  api.getGoals.mockResolvedValue({ goals: [] });
  await runAction({ do: 'add_goal', project: 'shop', title: 'Ship safely', text: 'why' }, [project], []);
  expect(api.createGoal).toHaveBeenCalledWith({ projectId: 'p1', title: 'Ship safely', description: 'why' });
});

test('a card moves or goes by its exact title, and two with the same title are left alone', async () => {
  api.getTasks.mockResolvedValue({ tasks: [{ id: 't1', projectId: 'p1', title: 'Fix login' }, { id: 't2', projectId: 'p2', title: 'Fix login' }] });
  await runAction({ do: 'move_task', project: 'shop', title: 'fix login', status: 'done' }, [project], []);
  expect(api.updateTask).toHaveBeenCalledWith('t1', { status: 'done' });
  await runAction({ do: 'delete_task', project: 'shop', title: 'Fix login' }, [project], []);
  expect(api.deleteTask).toHaveBeenCalledWith('t1');
  await expect(runAction({ do: 'move_task', project: 'shop', title: 'Nope', status: 'done' }, [project], [])).rejects.toThrow('no card called');

  api.getTasks.mockResolvedValue({ tasks: [{ id: 't1', projectId: 'p1', title: 'Twin' }, { id: 't3', projectId: 'p1', title: 'twin' }] });
  api.deleteTask.mockClear();
  await expect(runAction({ do: 'delete_task', project: 'shop', title: 'Twin' }, [project], [])).rejects.toThrow('2 cards');
  expect(api.deleteTask).not.toHaveBeenCalled();
});


test('the chat installs what Kepler knows, and nothing that does nothing', async () => {
  const item = { kind: 'plugin', slug: 'docs', name: 'Docs', source: 'google', category: 'docs' };
  const install = (name: string): Promise<string> => runAction({ do: 'install', name }, [], []);
  api.searchOfficialMarketplace.mockResolvedValue({ items: [item, { ...item, name: 'Idea', notConnected: 'Missing: a server.' }] });
  await install('docs');
  expect(api.installStorePlugin).toHaveBeenCalledTimes(1);
  expect(api.searchOfficialMarketplace).toHaveBeenCalledWith({ q: 'docs', live: false });
  await expect(install('Idea')).rejects.toThrow('Missing: a server.');
  await expect(install('Unknown')).rejects.toThrow('Choose it in the Market');
  expect(api.installStorePlugin).toHaveBeenCalledTimes(1);
});

test('an agent gets what is named and keeps the rest, or nothing changes at all', async () => {
  api.getOrganisationAgents.mockResolvedValue({ agents: [{ id: 'a1', name: 'QA', assigned_skill_slugs: ['old'], assigned_plugin_ids: ['p0'], assigned_mcp_server_ids: [] }] });
  api.getGovernorSummary.mockResolvedValue({ skills: [{ slug: 'webapp-testing', name: 'Webapp Testing', trustStatus: 'approved' }, { slug: 'new', name: 'New', trustStatus: 'unreviewed' }] });
  api.getStorePlugins.mockResolvedValue({ plugins: [{ id: 'p0', name: 'Docs' }] });
  api.getStoreMcpServers.mockResolvedValue({ servers: [{ id: 's1', name: 'Memory' }] });
  await runAction({ do: 'equip_agent', agent: 'qa', give: ['webapp testing', 'memory'], take: ['Docs'] }, [], []);
  expect(api.updateAgent).toHaveBeenCalledWith('a1', { assignedSkillSlugs: ['old', 'webapp-testing'], assignedPluginIds: [], assignedMcpServerIds: ['s1'] });
  await expect(runAction({ do: 'equip_agent', agent: 'QA', give: ['Memory', 'New'], take: [] }, [], [])).rejects.toThrow('waits for your review');
  expect(api.updateAgent).toHaveBeenCalledTimes(1);
});
