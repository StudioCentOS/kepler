import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import type { DefectRecord } from '../apiClient';
import { DefectRows, describeDefect } from './ProjectDefects';

const defect = (state: DefectRecord['state'], more: Partial<DefectRecord> = {}): DefectRecord => ({
  id: state,
  kind: 'service_down',
  subject: `${state}.service`,
  errorCode: 'exit_code',
  version: '1.4.0',
  times: 3,
  since: null,
  state,
  reason: null,
  runId: null,
  commit: null,
  updatedAt: '2026-12-24T10:00:00Z',
  ...more,
});

it('offers a repair only where nobody is at work and nothing is repaired', () => {
  const states = ['new', 'person', 'planning', 'working', 'saved', 'repaired', 'released', 'lost', 'gone'] as const;
  const page = renderToStaticMarkup(<DefectRows defects={states.map((state) => defect(state))} busy={false} onStart={() => undefined} />);
  const offered = [...page.matchAll(/aria-label="Repair (\w+)\.service"/g)].map((found) => found[1]);
  expect(offered).toEqual(['person', 'released', 'lost']);
});

it('never calls a repair released', () => {
  const page = renderToStaticMarkup(<DefectRows defects={[defect('repaired')]} busy={false} onStart={() => undefined} />);
  expect(page).toContain('repaired, not released');
});

it('counts one as once', () => {
  expect(describeDefect(defect('new', { times: 1 }))).toBe('Service down, exit code · once');
});

it('says why before the facts, and the commit by its short name', () => {
  const said = describeDefect(defect('released', { reason: 'run_failed', commit: 'a'.repeat(40) }));
  expect(said).toBe('The repair did not pass its check or its review. Service down, exit code · 3 times · aaaaaaa');
});
