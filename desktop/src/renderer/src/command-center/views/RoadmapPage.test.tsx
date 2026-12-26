// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { RoadmapRow } from '../../../../shared/roadmap';
import { api } from '../apiClient';
import { RoadmapPage } from './RoadmapPage';

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
afterEach(() => vi.restoreAllMocks());

const row = (id: string, more: Partial<RoadmapRow> = {}): RoadmapRow => ({
  id, key: `BREAD-${id}`, projectId: 'p1', project: 'Bakery', title: `Loaf ${id}`, words: `please bake ${id}`, theme: 'Oven', state: 'open',
  closed: false, personal: false, followerStopped: false, waitingForOwner: false, evidence: [], ticked: false, mine: true,
  createdAt: '2026-12-01T08:00:00Z', ...more,
});

const page = async (...rows: RoadmapRow[]): Promise<HTMLElement> => {
  vi.spyOn(api, 'roadmap').mockResolvedValue({
    rows, personal: { total: 2, closed: 1 }, round: { nobodyFollows: [], olderThanSevenDays: [], closedToday: [] },
  });
  const at = document.createElement('div');
  await act(async () => { createRoot(at).render(createElement(RoadmapPage, { query: '' })); });
  return at;
};
const press = async (at: Element | null | undefined): Promise<void> => {
  await act(async () => { (at as HTMLElement).click(); });
};

it('shows a real box for each row, its count and the words when it is opened', async () => {
  const at = await page(row('1', { follower: 'desk/t1' }), row('2', { closed: true, state: 'proved', proof: { saw: 'Saw it baked', where: 'oven', machine: 'desk' } }));
  expect(at.querySelector('summary')?.textContent).toBe('Oven1 / 2');
  expect([...at.querySelectorAll<HTMLInputElement>('input[type=checkbox]')].map((box) => box.checked)).toEqual([false, true]);
  expect(at.textContent).not.toContain('please bake');
  await press(at.querySelectorAll('li button')[1]);
  expect(at.textContent).toContain('please bake 2');
  expect(at.textContent).toContain('Saw it baked · oven · desk');
  expect(at.textContent).toContain('1 / 2');
});

it('ticks, takes the tick back, and says why when the server refuses', async () => {
  const at = await page(row('1'), row('2', { closed: true, state: 'proved', ticked: true }));
  const tick = vi.spyOn(api, 'tickRequest').mockResolvedValue(row('1'));
  const boxes = at.querySelectorAll('input[type=checkbox]');
  await press(boxes[0]);
  expect(tick).toHaveBeenLastCalledWith('1', true);
  await press(boxes[1]);
  expect(tick).toHaveBeenLastCalledWith('2', false);
  tick.mockRejectedValueOnce(new Error('Only the owner ticks a box.'));
  await press(boxes[0]);
  expect(at.querySelector('[role=alert]')?.textContent).toBe('Only the owner ticks a box.');
  expect((boxes[0] as HTMLInputElement).checked).toBe(false);
});

it('has a box nobody but the owner can tick', async () => {
  const at = await page(row('1', { mine: false }));
  expect(at.querySelector<HTMLInputElement>('input[type=checkbox]')?.disabled).toBe(true);
});

it('filters what waits for the owner and what nobody follows', async () => {
  const at = await page(row('1', { waitingForOwner: true, follower: 'desk/t1' }), row('2'), row('3', { follower: 'desk/t2' }));
  const buttons = at.querySelectorAll('[role=group] button');
  const titles = (): string[] => [...at.querySelectorAll('li strong')].map((title) => title.textContent ?? '');
  await press(buttons[1]);
  expect(titles()).toEqual(['Loaf 1']);
  await press(buttons[2]);
  expect(titles()).toEqual(['Loaf 2']);
});

it('leaves the keyboard on the row that took the place of the ticked one', async () => {
  const waiting = { waitingForOwner: true };
  const at = await page(row('1', waiting), row('2', waiting));
  document.body.append(at);
  await press([...at.querySelectorAll('button')].find((button) => button.textContent === 'Waiting for me'));
  const boxes = (): NodeListOf<HTMLInputElement> => at.querySelectorAll('input[type=checkbox]');
  vi.spyOn(api, 'tickRequest').mockResolvedValue(row('1'));
  const read = { personal: { total: 0, closed: 0 }, round: { nobodyFollows: [], olderThanSevenDays: [], closedToday: [] } };
  vi.mocked(api.roadmap).mockResolvedValue({ ...read, rows: [row('1', { closed: true, state: 'proved' }), row('2', waiting)] });
  boxes()[0].focus();
  await press(boxes()[0]);
  expect(boxes()).toHaveLength(1);
  expect(document.activeElement).toBe(boxes()[0]);
  at.remove();
});
