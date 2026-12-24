import { describe, expect, it, vi } from 'vitest';
import { agentMenu, defaultMember, deleteProjectPrompt, projectMenu, teamMenu, type ContextActions, type ContextTeams } from './contextMenu';
import type { MenuNode } from './cascadeMenu';

const actions = (): ContextActions => ({ selectProject: vi.fn(), selectAgent: vi.fn(), open: vi.fn() });
const teams: ContextTeams = {
  p1: [
    { agentId: 'dev', name: 'Programmer', role: 'worker', runtime: 'claude_code' },
    { agentId: 'arc', name: 'Architect', role: 'coordinator' },
  ],
  p2: null,
};
const byId = (nodes: MenuNode[], id: string) => nodes.find((node) => node.id === id)!;

describe('context menus', () => {
  it('lists members by role, coordinators first, each with its own actions', () => {
    const acts = actions();
    const nodes = agentMenu('p1', teams, 'dev', acts);
    expect(nodes.map((node) => [node.section, node.label])).toEqual([
      ['Coordinators', 'Architect'],
      ['Workers', 'Programmer'],
      ['Add', 'Agent market'],
      ['Add', 'New agent'],
      ['Add', 'Skills and plugins market'],
    ]);
    expect(byId(nodes, 'p1:dev').checked).toBe(true);
    byId(byId(nodes, 'p1:dev').children!, 'p1:dev:brain').onSelect!();
    expect(acts.open).toHaveBeenCalledWith({ kind: 'brain', scope: 'agent', projectId: 'p1', agentId: 'dev' });
  });

  it('offers team setup when a project has no team, and says when it is still loading', () => {
    expect(teamMenu('p2', teams, actions())[0]!.label).toBe('Set up a team');
    expect(teamMenu('p3', teams, actions())[0]!.label).toBe('Loading team…');
  });

  it('nests each project with its own actions and team', () => {
    const acts = actions();
    const nodes = projectMenu([{ id: 'p1', name: 'Shop' }, { id: 'p2', name: 'Gym' }], teams, 'p1', acts);
    expect(nodes.map((node) => node.label)).toEqual(['Shop', 'Gym', 'New project']);
    expect(byId(nodes, 'p1').checked).toBe(true);
    byId(byId(nodes, 'p2').children!, 'p2:switch').onSelect!();
    expect(acts.selectProject).toHaveBeenCalledWith('p2');
  });

  it('shows the coordinator until someone picks an agent, whatever the order of the roster', () => {
    const roster = teams.p1!;
    expect(defaultMember(roster)?.agentId).toBe('arc');
    expect(defaultMember(roster, 'dev')?.agentId).toBe('dev');
    expect(defaultMember(roster, 'gone')?.agentId).toBe('arc');
    expect(defaultMember([{ agentId: 'w', name: 'W', role: 'worker' }])?.agentId).toBe('w');
    expect(defaultMember(null)).toBeUndefined();
    expect(defaultMember(undefined)).toBeUndefined();
  });

  it('says what a project delete takes with it', () => {
    expect(deleteProjectPrompt('Atlas')).toBe('Delete project "Atlas" with its Brain notes, team, agents, runs, task cards, goals, routines, workflows and documents? This cannot be undone.');
  });
});
