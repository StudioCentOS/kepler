import { expect, it } from 'vitest';
import type { RoadmapRow } from '../../../shared/roadmap';
import { byTheme, matches } from './roadmapRows';

const row = (id: string, more: Partial<RoadmapRow> = {}): RoadmapRow => ({
  id, key: `BREAD-${id}`, projectId: 'p1', project: 'Bakery', title: `Loaf ${id}`, words: '', theme: 'Oven', state: 'open',
  closed: false, personal: false, followerStopped: false, waitingForOwner: false, evidence: [], ticked: false, mine: true,
  createdAt: '2026-12-01T08:00:00Z', ...more,
});

it('counts the whole theme and shows only what the filter leaves', () => {
  const rows = [row('1', { closed: true }), row('2'), row('3', { theme: 'oven' }), row('4', { theme: '' }), row('5', { theme: 'Door', closed: true })];
  const themes = byTheme(rows, (one) => !one.closed);
  expect(themes.map(({ theme, closed, total, rows: left }) => [theme, closed, total, left.length])).toEqual([['Oven', 1, 3, 2], ['', 0, 1, 1]]);
  expect(byTheme(rows, () => true).map(({ theme }) => theme)).toEqual(['Oven', 'Door', '']);
  expect(byTheme(rows, () => true)[0].rows.map(({ id }) => id)).toEqual(['2', '3', '1']);
});

it('a row whose agent stopped is followed by nobody', () => {
  expect(matches(row('1'), 'nobody', '')).toBe(true);
  expect(matches(row('1', { follower: 'desk/t1' }), 'nobody', '')).toBe(false);
  expect(matches(row('1', { follower: 'desk/t1', followerStopped: true }), 'nobody', '')).toBe(true);
  expect(matches(row('1', { closed: true }), 'nobody', '')).toBe(false);
  expect(matches(row('1'), 'mine', '')).toBe(false);
  expect(matches(row('1', { waitingForOwner: true }), 'mine', '')).toBe(true);
  expect(matches(row('1', { follower: 'desk/t1' }), 'all', 'T1')).toBe(true);
  expect(matches(row('1'), 'all', '', 'p2')).toBe(false);
});
