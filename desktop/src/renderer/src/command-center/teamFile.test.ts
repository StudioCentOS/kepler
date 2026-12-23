import { describe, expect, it } from 'vitest';
import type { TeamAssignableAgent } from '../../../shared/commandCenter';
import { arrivals, readTeam, writeTeam, type TeamFileMember } from './teamFile';

const agent = (id: string, name: string, system_prompt: string): TeamAssignableAgent => ({ id, name, system_prompt, runtime: 'opencode', enabled: true });
const members: TeamFileMember[] = [
  { name: 'Maker', role: 'worker', instructions: 'Build.', skills: ['rust'] },
  { name: 'Judge', role: 'reviewer', instructions: 'Read.', skills: [] },
];
const text = writeTeam(members);

describe('a team as a file', () => {
  it('comes back as it was, and refuses what is not a team', () => {
    expect(readTeam(text)).toEqual(members);
    for (const wrong of ['hello', 'null', '{}']) expect(() => readTeam(wrong)).toThrow(/not a team file/);
    expect(() => readTeam(text.replace('"reviewer"', '"owner"'))).toThrow('Member 2 of the file cannot be read.');
    expect(() => readTeam(text.replace('"version": 1', '"version": 2'))).toThrow(/newer/);
  });

  it('uses the agent that is the same, and never changes one that only has the name', () => {
    const list = arrivals([...members, members[1]!], [agent('x', 'maker', 'Build.\n'), agent('y', 'Judge', 'Something else.')]);
    expect(list.map(({ here, name }) => [here, name])).toEqual([['x', 'maker'], [undefined, 'Judge 2'], [undefined, 'Judge 3']]);
  });
});
