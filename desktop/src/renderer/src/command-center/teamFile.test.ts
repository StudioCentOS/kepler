import { describe, expect, it } from 'vitest';
import type { TeamAssignableAgent } from '../../../shared/commandCenter';
import { arrivals, readTeam, settle, writeTeam } from './teamFile';

const agent = (id: string, name: string, system_prompt: string): TeamAssignableAgent =>
  ({ id, name, system_prompt, runtime: 'opencode', enabled: true, command: 'secret-command', env: { TOKEN: 'secret-value' } }) as TeamAssignableAgent;
const lead = { agent_id: 'a', role: 'coordinator' as const, vertical: '', budget_limit_cents: null };
const worker = { agent_id: 'b', role: 'worker' as const, vertical: 'web', budget_limit_cents: 500 };

describe('a team as a file', () => {
  const text = writeTeam([lead, worker], [agent('a', 'Lead', 'Plan.'), agent('b', 'Maker', 'Build.')]);

  it('carries roles and instructions, never a command or a key', () => {
    expect(readTeam(text)).toEqual([
      { name: 'Lead', role: 'coordinator', vertical: '', budget_limit_cents: null, instructions: 'Plan.' },
      { name: 'Maker', role: 'worker', vertical: 'web', budget_limit_cents: 500, instructions: 'Build.' },
    ]);
    expect(text).not.toContain('secret');
    expect(() => writeTeam([lead, worker], [agent('a', 'Lead', 'Plan.')])).toThrow(/turned off or gone/);
  });

  it('refuses what is not a team', () => {
    expect(() => readTeam('hello')).toThrow(/not a team file/);
    expect(() => readTeam('null')).toThrow(/not a team file/);
    expect(() => readTeam(text.replace('"worker"', '"owner"'))).toThrow('Member 2 of the file cannot be read.');
    expect(() => readTeam(text.replace('"version": 1', '"version": 2'))).toThrow(/newer/);
  });

  it('uses the agent that is the same, and never changes one with the same name', async () => {
    const list = arrivals(readTeam(text), [agent('x', 'Lead', 'Plan.'), agent('y', 'maker', 'Something else.')]);
    expect(list.map(({ here, name }) => [here, name])).toEqual([['x', 'Lead'], [undefined, 'Maker 2']]);
    const added: string[] = [];
    const roster = await settle(list, async (name) => `new-${added.push(name)}`);
    expect(added).toEqual(['Maker 2']);
    expect(roster).toEqual([{ ...lead, agent_id: 'x' }, { ...worker, agent_id: 'new-1' }]);
  });
});
