import { afterEach, expect, test, vi } from 'vitest';
import type { TeamAssignableAgent, TeamView } from '../../../shared/commandCenter';
import { api } from './apiClient';
import { composeInstructions, EMPTY_LOADOUT } from './loadout';
import { allSkills, buildTeam, ticksOf, ticksOfTeam } from './teamBuild';

const agent = (id: string, slug: string): TeamAssignableAgent => ({ id, slug, name: id, runtime: 'opencode', enabled: true, system_prompt: 'x' });
const agents = [agent('boss', 'orchestrator'), agent('back', 'v02-backend'), agent('qa', 'v07-qa'), agent('rev', 'v09-code-review')];
const shelf = { agents, skills: [], plugins: [] };
const member = (agent_id: string, skills: string[] = [], plugins: string[] = []) => ({ agent_id, why: 'w', skills, plugins });

afterEach(() => vi.restoreAllMocks());

test('what Kepler chose is really given to the agents of the project', async () => {
  vi.spyOn(api, 'installAgent').mockImplementation(async (body) => ({ id: `copy of ${body.name}` }));
  const equip = vi.spyOn(api, 'equipCopy').mockResolvedValue({} as never);
  const save = vi.spyOn(api, 'updateProjectTeam').mockResolvedValue({} as TeamView);
  const { choice, loadouts } = ticksOf({ summary: '', by_model: true, workers: [member('back', ['rust'], ['figma']), member('qa')], reviewer: member('rev', ['review']) }, 'boss');

  await buildTeam({ id: 'p1', name: 'shop' }, choice, loadouts, shelf, [], [], 'Chosen by Kepler');

  expect(equip.mock.calls.map(([id, l]) => [id, l.skills, l.plugins])).toEqual([
    ['copy of back · shop', ['rust'], ['figma']],
    ['copy of rev · shop', ['review'], []],
  ]);
  expect(save.mock.calls[0]![1].members.map((m) => [m.agent_id, m.role])).toEqual([
    ['boss', 'coordinator'],
    ['copy of back · shop', 'worker'],
    ['qa', 'worker'],
    ['copy of rev · shop', 'reviewer'],
  ]);
});

test('the owner finds the library beside the Market, without what no agent may start', () => {
  const entry = (id: string, more = {}) => ({ kind: 'skill' as const, id, name: id, description: '', byHand: false, updatedAt: '', ...more });
  const market = [{ slug: 'rust', name: 'Rust of the Market', trustStatus: 'approved' }, { slug: 'seo', name: 'SEO', trustStatus: 'approved' }, { slug: 'old', name: 'Old', trustStatus: 'quarantined' }] as never;

  const found = allSkills([entry('rust'), entry('typescript'), entry('old'), entry('mine', { byHand: true }), entry('helper', { kind: 'agent' })], market);

  expect(found.map((skill) => skill.name)).toEqual(['rust', 'SEO', 'typescript']);
});

test('a saved team opens again with every tick', () => {
  const mine = { ...EMPTY_LOADOUT, skills: ['rust'], notes: 'Cents.', model: 'opencode/big' };
  const copy = { ...agent('copy', 'catalog-x'), system_prompt: composeInstructions(agents[1]!, 'p1', mine) };
  const row = (agent_id: string, role: string) => ({ agent_id, role, vertical: '', budget_limit_cents: null });
  const team = { team: {}, members: [row('boss', 'coordinator'), row('copy', 'worker'), row('rev', 'reviewer')] } as unknown as TeamView;

  const ticks = ticksOfTeam(team, [...agents, copy]);

  expect(ticks.choice).toEqual({ leadId: 'boss', workerIds: ['back', 'rev'], reviewerId: 'rev' });
  expect(ticks.loadouts).toEqual({ back: mine });
});
