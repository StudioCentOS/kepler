// A team as one file: who works on the project, who reviews, the instructions and the skills of each. Commands,
// environment and keys stay out, so the file can be given to somebody else. Who leads is of the place it arrives in.
import type { TeamAssignableAgent } from '../../../shared/commandCenter';

const KIND = 'kepler-team';
const MAX_MEMBERS = 50;
const MAX_INSTRUCTIONS = 40_000;

export interface TeamFileMember {
  name: string;
  role: 'worker' | 'reviewer';
  instructions: string;
  skills: string[];
}

export function writeTeam(members: TeamFileMember[]): string {
  return `${JSON.stringify({ kind: KIND, version: 1, members }, null, 2)}\n`;
}

export function readTeam(text: string): TeamFileMember[] {
  let file: { kind?: unknown; version?: unknown; members?: unknown } | null;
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
    const { role, instructions, skills } = row ?? {};
    if (!name || name.length > 100 || (role !== 'worker' && role !== 'reviewer') || typeof instructions !== 'string' || instructions.length > MAX_INSTRUCTIONS) {
      throw new Error(`Member ${index + 1} of the file cannot be read.`);
    }
    return { name, role, instructions, skills: Array.isArray(skills) ? skills.filter((slug): slug is string => typeof slug === 'string') : [] };
  });
}

export interface Arrival extends TeamFileMember {
  /** The agent that is here already with the same name and the same instructions. */
  here?: string;
}

/** What the file brings here. A new agent gets another name when the name is taken by one that works differently. */
export function arrivals(members: TeamFileMember[], agents: TeamAssignableAgent[]): Arrival[] {
  const taken = new Set(agents.map((agent) => agent.name.toLowerCase()));
  return members.map((member) => {
    const same = agents.find((agent) => agent.name.toLowerCase() === member.name.toLowerCase());
    if (same && (same.system_prompt ?? '').trim() === member.instructions.trim()) return { ...member, name: same.name, here: same.id };
    let name = member.name;
    for (let i = 2; taken.has(name.toLowerCase()); i += 1) name = `${member.name.slice(0, 95)} ${i}`;
    taken.add(name.toLowerCase());
    return { ...member, name };
  });
}
