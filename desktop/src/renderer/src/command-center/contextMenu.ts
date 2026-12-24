// What the Project / Team / Agent crumbs list, built from plain data so it can be tested without a DOM.
import type { MenuNode } from './cascadeMenu';
import { projectColor } from './projectColor';

export type ContextTarget =
  | { kind: 'project'; projectId: string }
  | { kind: 'tasks'; projectId: string; agentId?: string; taskId?: string }
  | { kind: 'brain'; scope: 'project' | 'team' | 'agent'; projectId: string; agentId?: string }
  | { kind: 'team'; projectId: string }
  | { kind: 'agent'; agentId: string }
  | { kind: 'new-agent' }
  | { kind: 'agent-market'; projectId?: string }
  | { kind: 'new-project' }
  | { kind: 'market' };

export interface ContextProject {
  id: string;
  name: string;
  createdAt?: string;
}

export interface ContextMember {
  agentId: string;
  name: string;
  role: string;
  runtime?: string;
}

/** `null` means the project has no team yet; `undefined` means it has not loaded. */
export type ContextTeams = Record<string, ContextMember[] | null | undefined>;

export interface ContextActions {
  selectProject: (projectId: string) => void;
  selectAgent: (projectId: string, agentId: string) => void;
  open: (target: ContextTarget) => void;
}

const ROLES: Array<[string, string]> = [
  ['coordinator', 'Coordinators'],
  ['worker', 'Workers'],
  ['reviewer', 'Reviewers'],
  ['monitor', 'Monitors'],
];

/** What the browser asks before a project goes: say what goes with it, not only its name. */
export function deleteProjectPrompt(name: string): string {
  return `Delete project "${name}" with its Brain notes, team, agents, runs, task cards, goals, routines, workflows and documents? This cannot be undone.`;
}

/**
 * The agent a crumb or a Brain view shows before anyone picks one: the one picked for this project,
 * else the coordinator (the Orchestrator), else the first member. Never a worker by list order.
 */
export function defaultMember(team: ContextMember[] | null | undefined, pickedId?: string): ContextMember | undefined {
  if (!team?.length) return undefined;
  return team.find((member) => member.agentId === pickedId) ?? team.find((member) => member.role === 'coordinator') ?? team[0];
}

function memberActions(projectId: string, member: ContextMember, actions: ContextActions): MenuNode[] {
  const id = `${projectId}:${member.agentId}`;
  return [
    { id: `${id}:use`, label: 'Work with this agent', onSelect: () => actions.selectAgent(projectId, member.agentId) },
    { id: `${id}:profile`, label: 'Open profile', onSelect: () => actions.open({ kind: 'agent', agentId: member.agentId }) },
    {
      id: `${id}:brain`,
      label: 'Agent brain',
      onSelect: () => actions.open({ kind: 'brain', scope: 'agent', projectId, agentId: member.agentId }),
    },
    { id: `${id}:tasks`, label: 'Its tasks', onSelect: () => actions.open({ kind: 'tasks', projectId, agentId: member.agentId }) },
  ];
}

function rosterNodes(
  projectId: string,
  team: ContextMember[] | null | undefined,
  selectedAgentId: string | undefined,
  actions: ContextActions,
): MenuNode[] {
  if (team === undefined) return [{ id: `${projectId}:loading`, label: 'Loading team…' }];
  if (!team?.length) {
    return [{ id: `${projectId}:setup`, label: 'Set up a team', onSelect: () => actions.open({ kind: 'team', projectId }) }];
  }
  // The runtime is worth a line only for the members that differ from most of the team.
  const count = (runtime: string | undefined) => team.filter((member) => member.runtime === runtime).length;
  const usual = team.map((member) => member.runtime).sort((x, y) => count(y) - count(x))[0];
  return ROLES.flatMap(([role, heading]) =>
    team
      .filter((member) => member.role === role)
      .map((member) => ({
        id: `${projectId}:${member.agentId}`,
        label: member.name,
        hint: member.runtime === usual ? undefined : member.runtime,
        section: heading,
        face: member.agentId,
        checked: member.agentId === selectedAgentId,
        children: memberActions(projectId, member, actions),
      })),
  );
}

export function projectMenu(
  projects: ContextProject[],
  teams: ContextTeams,
  activeProjectId: string | undefined,
  actions: ContextActions,
): MenuNode[] {
  return [
    ...projects.map((project): MenuNode => ({
      id: project.id,
      label: project.name,
      section: 'Projects',
      dot: 'project',
      color: projectColor(projects, project.id),
      checked: project.id === activeProjectId,
      children: [
        { id: `${project.id}:switch`, label: 'Switch to this project', section: 'Project', onSelect: () => actions.selectProject(project.id) },
        { id: `${project.id}:open`, label: 'Open project', section: 'Project', onSelect: () => actions.open({ kind: 'project', projectId: project.id }) },
        { id: `${project.id}:board`, label: 'Task board', section: 'Project', onSelect: () => actions.open({ kind: 'tasks', projectId: project.id }) },
        {
          id: `${project.id}:memory`,
          label: 'Project brain',
          section: 'Project',
          onSelect: () => actions.open({ kind: 'brain', scope: 'project', projectId: project.id }),
        },
        ...rosterNodes(project.id, teams[project.id], undefined, actions),
      ],
    })),
    { id: 'new-project', label: 'New project', section: 'Add', onSelect: () => actions.open({ kind: 'new-project' }) },
  ];
}

export function teamMenu(projectId: string, teams: ContextTeams, actions: ContextActions): MenuNode[] {
  return [
    ...rosterNodes(projectId, teams[projectId], undefined, actions),
    { id: 'team-brain', label: 'Team brain', section: 'Team', onSelect: () => actions.open({ kind: 'brain', scope: 'team', projectId }) },
    { id: 'team-board', label: 'Team tasks', section: 'Team', onSelect: () => actions.open({ kind: 'tasks', projectId }) },
    { id: 'team-market', label: 'Choose agents from the market', section: 'Team', onSelect: () => actions.open({ kind: 'agent-market', projectId }) },
    { id: 'team-edit', label: 'Edit team', section: 'Team', onSelect: () => actions.open({ kind: 'team', projectId }) },
  ];
}

export function agentMenu(
  projectId: string,
  teams: ContextTeams,
  selectedAgentId: string | undefined,
  actions: ContextActions,
): MenuNode[] {
  return [
    ...rosterNodes(projectId, teams[projectId], selectedAgentId, actions),
    { id: 'agent-market', label: 'Agent market', section: 'Add', onSelect: () => actions.open({ kind: 'agent-market' }) },
    { id: 'new-agent', label: 'New agent', section: 'Add', onSelect: () => actions.open({ kind: 'new-agent' }) },
    { id: 'market', label: 'Skills and plugins market', section: 'Add', onSelect: () => actions.open({ kind: 'market' }) },
  ];
}
