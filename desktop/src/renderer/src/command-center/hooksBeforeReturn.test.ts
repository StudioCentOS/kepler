import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, it } from 'vitest';

// A hook after an early return makes React stop the whole app (error 310) the moment the person signs in.
it('the app calls every hook before it can return a sign-in screen', () => {
  const source = readFileSync(join(__dirname, 'CommandCenterApp.tsx'), 'utf8');
  const body = source.slice(source.indexOf('export function CommandCenterApp'));
  const firstScreen = body.indexOf('  if (authError) {');
  expect(firstScreen).toBeGreaterThan(0);
  expect(body.slice(firstScreen).match(/^ {2}(?:const .*= )?use[A-Z]\w*\(/gm) ?? []).toEqual([]);
});
