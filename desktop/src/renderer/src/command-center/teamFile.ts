// A team as one file: who is in it, the role of each and the instructions they work with. Commands, environment
// and keys stay out, so the file can be given to somebody else.
import type { TeamAssignableAgent, TeamMemberRole, TeamView } from '../../../shared/commandCenter';
import { TEAM_ROLE_ORDER } from './teamsRoster';

const KIND = 'kepler-team';
const MAX_MEMBERS = 50;
const MAX_INSTRUCTIONS = 40_000;

export interface TeamFileMember {
  name: string;
  role: TeamMemberRole;
  vertical: string;
  budget_limit_cents: number | null;
  instructions: string;
}

type Members = TeamView['members'];

export function writeTeam(members: Members, agents: TeamAssignableAgent[]): string {
  const rows = members.flatMap((member): TeamFileMember[] => {
    const agent = agents.find((candidate) => candidate.id === member.agent_id);
    return agent
      ? [{ name: agent.name, role: member.role, vertical: member.vertical ?? '', budget_limit_cents: member.budget_limit_cents ?? null, instructions: agent.system_prompt ?? '' }]
      : [];
  });
  if (rows.length < members.length) throw new Error('An agent of this team is turned off or gone, so the file would miss it. Change the roster first.');
  return `${JSON.stringify({ kind: KIND, version: 1, members: rows }, null, 2)}\n`;
}

export function readTeam(text: string): TeamFileMember[] {
  let file: { kind?: unknown; version?: unknown; members?: unknown };
  try {
    file = JSON.parse(text) as typeof file;
  } catch {
    throw new Error('This is not a team file.');
  }
  if (file?.kind !== KIND || !Array.isArray(file.members)) throw new Error('This is not a team file.');
  if (file.version !== 1) throw new Error('This team file is from a newer Kepler.');
  if (file.members.length === 0 || file.members.length > MAX_MEMBERS) throw new Error(`A team file has from 1 to ${MAX_MEMBERS} members.`);
  return (file.members as Array<Record<string, unknown> | null>).map((row, index) => {
    const name = typeof row?.name === 'string' ? row.name.trim() : '';
    const role = TEAM_ROLE_ORDER.find((known) => known === row?.role);
    const instructions = typeof row?.instructions === 'string' ? row.instructions : '';
    const budget = row?.budget_limit_cents ?? null;
    if (!name || name.length > 100 || !role || instructions.length > MAX_INSTRUCTIONS || (budget !== null && !(Number.isInteger(budget) && Number(budget) >= 0))) {
      throw new Error(`Member ${index + 1} of the file cannot be read.`);
    }
    return { name, role, vertical: typeof row?.vertical === 'string' ? row.vertical.slice(0, 100) : '', budget_limit_cents: budget as number | null, instructions };
  });
}

export interface Arrival {
  member: TeamFileMember;
  /** The agent that is here already with the same name and the same instructions. */
  here?: string;
  /** The name the new one gets: another agent can have the name with other instructions. */
  name: string;
}

export function arrivals(members: TeamFileMember[], agents: TeamAssignableAgent[]): Arrival[] {
  const taken = new Map(agents.map((agent) => [agent.name.toLowerCase(), agent]));
  const given = new Map<string, string>();
  return members.map((member) => {
    const same = taken.get(member.name.toLowerCase());
    if (same && (same.system_prompt ?? '').trim() === member.instructions.trim()) return { member, here: same.id, name: same.name };
    const key = `${member.name.toLowerCase()}\n${member.instructions}`;
    let name = given.get(key) ?? member.name;
    for (let i = 2; !given.has(key) && (taken.has(name.toLowerCase()) || [...given.values()].some((other) => other.toLowerCase() === name.toLowerCase())); i += 1) {
      name = `${member.name.slice(0, 95)} ${i}`;
    }
    given.set(key, name);
    return { member, name };
  });
}

/** Adds the agents that are missing, once each, and gives back the roster to check and save. */
export async function settle(list: Arrival[], add: (name: string, instructions: string) => Promise<string>): Promise<Members> {
  const added = new Map<string, string>();
  const members: Members = [];
  for (const { member, here, name } of list) {
    const id = here ?? added.get(name) ?? (await add(name, member.instructions));
    if (!here) added.set(name, id);
    members.push({ agent_id: id, role: member.role, vertical: member.vertical, budget_limit_cents: member.budget_limit_cents });
  }
  return members;
}
