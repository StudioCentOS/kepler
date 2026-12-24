// Gives a project its team, the same way for a team chosen by Kepler, one made by hand, and one asked in chat.
import type { AgentSkill, EngineeringVertical, TeamAssignableAgent, TeamView } from '../../../shared/commandCenter';
import type { LibraryEntry } from '../../../shared/library';
import type { InstalledPlugin } from '../../../shared/storeCatalog';
import { api } from './apiClient';
import { composeInstructions, copyName, copySlug, EMPTY_LOADOUT, isPlain, readCopy, type Loadout } from './loadout';
import { teamMembers, type TeamChoice } from './teamChoice';

export interface ProposedMember {
  agent_id: string;
  why: string;
  skills: string[];
  plugins: string[];
}

export interface TeamProposal {
  summary: string;
  workers: ProposedMember[];
  reviewer: ProposedMember | null;
  /** False when no model answered and the files of the project decided. */
  by_model: boolean;
}

export type ShelfSkill = Pick<AgentSkill, 'slug' | 'name' | 'description'>;

/** What can be put in a team today. */
export interface Shelf {
  agents: TeamAssignableAgent[];
  skills: ShelfSkill[];
  plugins: InstalledPlugin[];
}

const LEAD = 'orchestrator';
export const leadOf = (agents: TeamAssignableAgent[]): string => (agents.find((a) => a.slug === LEAD) ?? agents[0])?.id ?? '';

/** The owner's library with the skills taken in the Market. One that only a person starts reaches no agent. */
export function allSkills(library: LibraryEntry[], installed: AgentSkill[]): ShelfSkill[] {
  const paused = new Set(installed.filter((skill) => skill.trustStatus !== 'approved').map((skill) => skill.slug));
  const all = new Map<string, ShelfSkill>();
  for (const { kind, byHand, id, name, description } of library) {
    if (kind === 'skill' && !byHand && !paused.has(id)) all.set(id, { slug: id, name, description });
  }
  for (const { slug, name, description, trustStatus } of installed) {
    if (trustStatus === 'approved' && !all.has(slug)) all.set(slug, { slug, name, description });
  }
  return [...all.values()].sort((a, b) => a.name.localeCompare(b.name));
}

/** The agents that are switched on, and only the skills and plugins that were installed and work. */
export async function readShelf(): Promise<Shelf> {
  const [all, governor, store, library] = await Promise.all([
    api.getOrganisationAgents(),
    api.getGovernorSummary(),
    api.getStorePlugins(),
    // A server without a folder of skills has no library: the Market alone is enough to make a team.
    api.library().then((found) => found.entries, () => []),
  ]);
  return {
    agents: all.agents.filter((agent) => agent.enabled),
    skills: allSkills(library, governor.skills),
    plugins: store.plugins.filter((plugin) => plugin.enabled && !plugin.notConnected).sort((a, b) => a.name.localeCompare(b.name)),
  };
}

/** A proposal as the ticks of the screen, so that the owner can change any of it. */
export function ticksOf(proposal: TeamProposal, leadId: string): { choice: TeamChoice; loadouts: Record<string, Loadout> } {
  const members = [...proposal.workers, ...(proposal.reviewer ? [proposal.reviewer] : [])];
  return {
    choice: { leadId, workerIds: members.map((m) => m.agent_id), reviewerId: proposal.reviewer?.agent_id ?? '' },
    loadouts: Object.fromEntries(members.map((m) => [m.agent_id, { ...EMPTY_LOADOUT, skills: m.skills, plugins: m.plugins }])),
  };
}

/** Members with something of their own join as a copy made for this project; the others join as they are. */
export async function buildTeam(
  project: { id: string; name: string },
  choice: TeamChoice,
  loadouts: Record<string, Loadout>,
  shelf: Shelf,
  verticals: EngineeringVertical[],
  before: TeamView['members'],
  note: string,
): Promise<void> {
  const roster = [...shelf.agents];
  const worn = new Map<string, string>();
  for (const id of new Set([...choice.workerIds, choice.reviewerId])) {
    const base = shelf.agents.find((agent) => agent.id === id);
    const loadout = loadouts[id];
    if (!base || id === choice.leadId || !loadout || isPlain(loadout)) continue;
    const mission = verticals.find((v) => v.name === base.name)?.mission;
    const instructions = composeInstructions(base, project.id, loadout, mission);
    const copy = (await api.installAgent({ name: copyName(base, project.name), slug: copySlug(base, project.id), instructions })).id;
    // An agent already there keeps its profile when it is installed again, so the profile is written after.
    await api.equipCopy(copy, loadout);
    worn.set(id, copy);
    roster.push({ ...base, id: copy });
  }
  const of = (id: string): string => worn.get(id) ?? id;
  const dressed = { leadId: choice.leadId, workerIds: choice.workerIds.map(of), reviewerId: choice.reviewerId && of(choice.reviewerId) };
  const members = teamMembers(dressed, roster, verticals, before.map((m) => ({ ...m, agent_id: of(m.agent_id) })));
  await api.updateProjectTeam(project.id, { members, note });
}

/** The team of a project as ticks: a copy shows as the agent it was made from, with what it carries. */
export function ticksOfTeam(team: TeamView, agents: TeamAssignableAgent[]): { choice: TeamChoice; loadouts: Record<string, Loadout>; before: TeamView['members'] } {
  const copies = new Map(agents.map((agent) => [agent.id, readCopy(agent)]));
  const base = (id: string): string => copies.get(id)?.base ?? id;
  const of = (role: string): string[] => team.members.filter((m) => m.role === role).map((m) => base(m.agent_id));
  return {
    choice: {
      leadId: of('coordinator')[0] ?? leadOf(agents),
      // The reviewer is ticked too: the list of reviewers offers only the ones that are.
      workerIds: [...of('worker'), ...of('monitor'), ...of('reviewer')],
      reviewerId: of('reviewer')[0] ?? '',
    },
    loadouts: Object.fromEntries(
      team.members.flatMap((m) => {
        const copy = copies.get(m.agent_id);
        return copy ? [[copy.base, { skills: copy.skills, plugins: copy.plugins, notes: copy.notes, model: copy.model }]] : [];
      }),
    ),
    before: team.members.map((m) => ({ ...m, agent_id: base(m.agent_id) })),
  };
}
