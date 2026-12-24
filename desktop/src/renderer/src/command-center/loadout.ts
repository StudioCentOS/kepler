// What an agent carries on one project: skills, plugins, a model and words of the owner. It goes into a copy
// of the agent made for that project, so the agent of the other projects stays as it is.
import type { TeamAssignableAgent } from '../../../shared/commandCenter';

export interface Loadout {
  skills: string[];
  plugins: string[];
  /** Instructions for this project only. */
  notes: string;
  /** Empty when Kepler chooses the model of each order. */
  model: string;
}

/** A worker reads three skills with an order: a fourth would be ticked and never read. */
export const SKILLS_MAX = 3;
export const EMPTY_LOADOUT: Loadout = { skills: [], plugins: [], notes: '', model: '' };
export const isPlain = (loadout: Loadout): boolean => !loadout.skills.length && !loadout.plugins.length && !loadout.notes.trim() && !loadout.model.trim();

export interface ProjectCopy extends Loadout {
  base: string;
  project: string;
}

const MARK = '\n<!-- kepler:loadout ';
/** The control plane refuses longer instructions. */
export const INSTRUCTIONS_MAX = 40_000;

/** Null for an agent installed from the Market; filled for a copy made for one project. */
export function readCopy(agent: Pick<TeamAssignableAgent, 'system_prompt'>): ProjectCopy | null {
  const line = agent.system_prompt?.split(MARK)[1]?.split(' -->')[0];
  if (!line) return null;
  try {
    const value = JSON.parse(line) as Partial<ProjectCopy>;
    if (typeof value.base !== 'string' || typeof value.project !== 'string') return null;
    return { base: value.base, project: value.project, skills: value.skills ?? [], plugins: value.plugins ?? [], notes: value.notes ?? '', model: value.model ?? '' };
  } catch {
    return null;
  }
}

/** Names are unique in an organisation: a copy carries its project. */
export const copyName = (base: TeamAssignableAgent, project: string): string => `${base.name} · ${project}`.slice(0, 100);

/** The name a screen shows: the one of the agent the copy was made from. */
export function shownName(agent: TeamAssignableAgent, agents: TeamAssignableAgent[]): string {
  const copy = readCopy(agent);
  return (copy && agents.find((a) => a.id === copy.base)?.name) || agent.name;
}

export const installedAgents = (agents: TeamAssignableAgent[]): TeamAssignableAgent[] => agents.filter((agent) => !readCopy(agent));

const clean = (text: string): string => text.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');

export function copySlug(base: TeamAssignableAgent, projectId: string): string {
  const stem = clean(base.slug?.replace(/^catalog-/, '') || base.id.slice(0, 8)).slice(0, 80);
  return `catalog-${stem}-p-${clean(projectId).slice(-12)}`;
}

export const agentSlug = (name: string): string => `catalog-my-${clean(name).slice(0, 80)}`;

/**
 * The base agent's instructions, then what the owner adds for this project. Its skills and plugins are not
 * written here: they are in the profile of the copy, which is what a worker starts with.
 */
export function composeInstructions(base: TeamAssignableAgent, projectId: string, loadout: Loadout, role = ''): string {
  const parts = [base.system_prompt?.trim() || `You are ${base.name}. ${role}`.trim()];
  if (loadout.notes.trim()) parts.push(`## On this project\n${loadout.notes.trim()}`);
  // `-->` would end the marker early.
  const marker = JSON.stringify({ base: base.id, project: projectId, ...loadout }).replaceAll('>', '\\u003e');
  const text = `${parts.join('\n\n')}${MARK}${marker} -->`;
  if (text.length > INSTRUCTIONS_MAX) {
    throw new Error(`${base.name}: the instructions are too long (${text.length} of ${INSTRUCTIONS_MAX} characters).`);
  }
  return text;
}
