import { expect, test } from 'vitest';
import type { TeamAssignableAgent } from '../../../shared/commandCenter';
import { composeInstructions, copyName, copySlug, EMPTY_LOADOUT, installedAgents, isPlain, readCopy, shownName } from './loadout';

const base = { id: 'a1', name: 'Backend', slug: 'v02-backend', system_prompt: '', enabled: true } as TeamAssignableAgent;

test('a copy keeps what the owner chose, word for word', () => {
  const loadout = { skills: ['sql'], plugins: ['p1'], notes: 'Prices are in cents --> never in euros.', model: 'opencode/big' };
  const text = composeInstructions(base, 'proj-1', loadout, 'Writes services.');

  expect(text).toContain('You are Backend. Writes services.');
  expect(text).toContain('## On this project\nPrices are in cents --> never in euros.');
  expect(readCopy({ system_prompt: text })).toEqual({ base: 'a1', project: 'proj-1', ...loadout });
});

test('a copy made before models and notes is still read', () => {
  const old = 'You are Backend.\n<!-- kepler:loadout {"base":"a1","project":"p","skills":["sql"],"plugins":[]} -->';

  expect(readCopy({ system_prompt: old })).toEqual({ base: 'a1', project: 'p', ...EMPTY_LOADOUT, skills: ['sql'] });
});

test('an agent with nothing of its own needs no copy', () => {
  expect(isPlain({ ...EMPTY_LOADOUT, notes: '  ' })).toBe(true);
  expect(isPlain({ ...EMPTY_LOADOUT, model: 'opencode/big' })).toBe(false);
});

test('a project copy is not offered again and has its own slug per project', () => {
  const copy = { ...base, id: 'c1', system_prompt: composeInstructions(base, 'proj-1', { ...EMPTY_LOADOUT, skills: ['sql'] }) };

  expect(installedAgents([base, copy]).map((a) => a.id)).toEqual(['a1']);
  expect(copySlug(base, 'proj-1')).toMatch(/^catalog-v02-backend-p-[a-z0-9-]+$/);
  expect(copySlug(base, 'proj-1')).not.toBe(copySlug(base, 'proj-2'));
  expect(copyName(base, 'shop')).not.toBe(base.name);
  expect(shownName({ ...copy, name: copyName(base, 'shop') }, [base])).toBe('Backend');
});

test('instructions that are too long are refused before anything is saved', () => {
  expect(() => composeInstructions(base, 'p', { ...EMPTY_LOADOUT, notes: 'x'.repeat(41_000) })).toThrow(/too long/);
});
