import { describe, expect, it } from 'vitest';
import type { Goal, Task } from '../../../shared/commandCenter';
import { buildLanes, filterBoard, goalProgress, NO_GOAL, orderGoals } from './hyperBoard';

const task = (id: string, status: Task['status'], goalId?: string): Task =>
  ({ id, key: `K-${id}`, title: id, projectId: 'p', status, priority: 'medium', goalId, updatedAt: '2026-12-19T10:00:00Z' }) as unknown as Task;
const goal = (id: string, status: Goal['status'], createdAt: string): Goal =>
  ({ id, projectId: 'p', title: `Goal ${id}`, status, createdAt }) as unknown as Goal;

describe('goals on the board', () => {
  it('counts progress from the cards the board holds', () => {
    const tasks = [task('1', 'done', 'g'), task('2', 'todo', 'g'), task('3', 'done', 'g'), task('4', 'done'), task('5', 'done', 'other')];
    expect(goalProgress('g', tasks)).toEqual({ total: 3, done: 2, percent: 67 });
    expect(goalProgress('none-yet', tasks)).toEqual({ total: 0, done: 0, percent: 0 });
  });

  it('narrows the board to one goal, or to the cards with no goal', () => {
    const tasks = [task('1', 'todo', 'g'), task('2', 'todo'), task('3', 'todo', 'h')];
    expect(filterBoard(tasks, { goalId: 'g' }).map((t) => t.id)).toEqual(['1']);
    expect(filterBoard(tasks, { goalId: NO_GOAL }).map((t) => t.id)).toEqual(['2']);
    expect(filterBoard(tasks, {}).length).toBe(3);
  });

  it('groups by goal with the goal title, and the cards without one last', () => {
    const tasks = [task('1', 'todo'), task('2', 'todo', 'b'), task('3', 'todo', 'a')];
    const lanes = buildLanes(tasks, 'goal', { agents: [], projects: [], goals: [goal('a', 'open', '1'), goal('b', 'open', '2')] });
    expect(lanes.map((lane) => lane.label)).toEqual(['Goal a', 'Goal b', 'No goal']);
  });

  it('lists open goals first, oldest first, then done and dropped ones', () => {
    const ordered = orderGoals([goal('d', 'dropped', '1'), goal('o2', 'open', '3'), goal('x', 'done', '0'), goal('o1', 'open', '2')]);
    expect(ordered.map((g) => g.id)).toEqual(['o1', 'o2', 'x', 'd']);
  });
});
