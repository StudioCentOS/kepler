import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';

// The settings open over any view, so the names cannot wait for the settings view to be the active one.
it('loads the people of the team whatever view is open', () => {
  const source = readFileSync(new URL('./CommandCenterApp.tsx', import.meta.url), 'utf8');
  const always = source.slice(source.indexOf('api.getModelRoutes()'), source.indexOf("if (activeView === 'automations' || activeView === 'workflows')"));
  expect(always).toContain('setMembers(result.members)');
});
