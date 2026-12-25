import { expect, it } from 'vitest';
import type { HistoryMessage } from '../../../shared/terminals';
import { between, dayAfter, dayOf, duration, partners } from './agentHistory';

const message = (id: string, from: string | null, to: string | null, author: HistoryMessage['author'] = null): HistoryMessage =>
  ({ id, at: '2026-03-01T10:00:00Z', from, to, author, project: 'shop', text: id, letters: 1, arrived: true, answeredAfter: null });

const day = [
  message('one', 'desk/t1', 'far/t2'),
  message('two', 'far/t2', 'desk/t1'),
  message('three', 'desk/t1', 'far/t3'),
  message('four', null, 'desk/t1', 'person'),
  message('five', null, 'desk/t1', 'unknown'),
];

it('keeps a conversation to its two sides', () => {
  const ids = (id: string, other: string): string[] => between(day, id, other).map((one) => one.id);
  expect(ids('desk/t1', 'far/t2')).toEqual(['one', 'two']);
  expect(ids('desk/t1', 'you')).toEqual(['four']);
  expect(ids('desk/t1', '')).toHaveLength(5);
  expect(ids('far/t3', '')).toEqual(['three']);
});

it('names the person first and never names who is not known', () => {
  expect(partners(day, 'desk/t1')).toEqual(['you', 'far/t2', 'far/t3']);
});

it('goes from day to day where the person is, also when the clock changes', () => {
  expect(dayOf(dayAfter(new Date(2026, 2, 28, 23, 30), 1))).toBe('2026-03-29');
  expect(dayOf(dayAfter(new Date(2026, 2, 29), 1))).toBe('2026-03-30');
});

it('says a time in one unit', () => {
  expect(duration(42)).toBe('42 seconds');
  expect(duration(5_400)).toBe('1.5 hours');
});
