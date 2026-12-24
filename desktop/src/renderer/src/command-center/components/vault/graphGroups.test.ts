import { expect, it } from 'vitest';
import { graphGroups, VAULT_COLORS } from './GraphPane';

it('gives a vault the colour it has in the list, and a folder one that no vault uses', () => {
  const groups = graphGroups([':team', ':project', ':project', 'recipes', 'recipes', 'recipes'], (id) => id);
  const color = (id: string) => groups.find((group) => group.id === id)!.color;
  expect(color(':project')).toBe(VAULT_COLORS.project);
  expect(color(':team')).toBe(VAULT_COLORS.team);
  expect(Object.values(VAULT_COLORS)).not.toContain(color('recipes'));
});
