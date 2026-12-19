import { describe, expect, it } from 'vitest';
import type { Task } from '../../../shared/commandCenter';
import {
  ancestorsOf, buildForest, canMoveUnder, deleteTaskPrompt, descendants, isLate, isFiltering, matchesTreeFilter,
  placementFor, progressOf, visibleIds, zoneAt,
} from './taskHierarchy';

const task = (id: string, parentId?: string, over: Partial<Task> = {}): Task =>
  ({ id, key: `K-${id}`, title: id, projectId: 'p', status: 'todo', priority: 'medium', parentId, position: 0, createdAt: `2026-12-19T10:00:0${id.length}Z`, ...over }) as unknown as Task;

// Backend > API > Auth > JWT ; Backend > Database ; Frontend
const tasks = [
  task('Backend'), task('Frontend', undefined, { position: 2048 }),
  task('API', 'Backend', { position: 1024 }), task('Database', 'Backend', { position: 2048 }),
  task('Auth', 'API'), task('JWT', 'Auth', { status: 'done' }), task('Refresh', 'Auth'),
];

describe('task hierarchy', () => {
  it('builds a tree of any depth, siblings in position order', () => {
    const forest = buildForest([...tasks].reverse());
    expect(forest.roots.map((n) => n.task.id)).toEqual(['Backend', 'Frontend']);
    expect(forest.byId.get('Backend')!.children.map((n) => n.task.id)).toEqual(['API', 'Database']);
    expect(descendants(forest.byId.get('Backend')!).map((n) => n.task.id)).toEqual(['API', 'Auth', 'JWT', 'Refresh', 'Database']);
    expect(ancestorsOf(forest, 'JWT').map((n) => n.task.id)).toEqual(['Backend', 'API', 'Auth']);
  });

  it('counts the leaves for a parent and nothing for a card without children', () => {
    const forest = buildForest(tasks);
    expect(progressOf(forest.byId.get('Backend')!)).toEqual({ done: 1, total: 3, percent: 33 });
    expect(progressOf(forest.byId.get('Auth')!)).toEqual({ done: 1, total: 2, percent: 50 });
    expect(progressOf(forest.byId.get('Frontend')!)).toBeNull();
  });

  it('keeps every card when a link is broken or loops', () => {
    const forest = buildForest([task('A', 'B'), task('B', 'C'), task('C', 'A'), task('D', 'missing'), task('E', 'E')]);
    expect(forest.roots.map((n) => n.task.id).sort()).toEqual(['A', 'B', 'C', 'D', 'E']);
  });

  it('refuses a move under itself or under a descendant', () => {
    const forest = buildForest(tasks);
    expect(canMoveUnder(forest, 'Backend', 'Backend')).toBe(false);
    expect(canMoveUnder(forest, 'Backend', 'JWT')).toBe(false);
    expect(canMoveUnder(forest, 'JWT', 'Frontend')).toBe(true);
    expect(canMoveUnder(forest, 'JWT', undefined)).toBe(true);
    expect(canMoveUnder(forest, 'JWT', 'nowhere')).toBe(false);
  });

  it('turns a drop into a parent and a place among the siblings', () => {
    const forest = buildForest(tasks);
    const api = forest.byId.get('API')!;
    expect(placementFor(forest, api, 'inside')).toEqual({ parentId: 'API' });
    expect(placementFor(forest, api, 'before')).toEqual({ parentId: 'Backend', beforeId: 'API' });
    expect(placementFor(forest, api, 'after')).toEqual({ parentId: 'Backend', beforeId: 'Database' });
    expect(placementFor(forest, forest.byId.get('Database')!, 'after')).toEqual({ parentId: 'Backend', beforeId: undefined });
    expect(placementFor(forest, forest.byId.get('Backend')!, 'after')).toEqual({ parentId: undefined, beforeId: 'Frontend' });
    expect(zoneAt(2, 40)).toBe('before');
    expect(zoneAt(20, 40)).toBe('inside');
    expect(zoneAt(38, 40)).toBe('after');
  });

  it('filters without losing the branches that lead to a match', () => {
    const forest = buildForest(tasks);
    const open = visibleIds(forest, (t) => matchesTreeFilter(t, { kind: 'open' }, '2026-12-19'));
    expect(open.has('JWT')).toBe(false);
    expect(open.has('Refresh') && open.has('Auth') && open.has('API') && open.has('Backend')).toBe(true);
    const blockedTasks = tasks.map((t) => (t.id === 'Refresh' ? { ...t, status: 'blocked' as const } : t));
    const blocked = visibleIds(buildForest(blockedTasks), (t) => matchesTreeFilter(t, { kind: 'blocked' }, '2026-12-19'));
    expect([...blocked].sort()).toEqual(['API', 'Auth', 'Backend', 'Refresh']);
    expect(isFiltering({ kind: 'all' })).toBe(false);
    expect(isFiltering({ kind: 'all', agentId: 'a' })).toBe(true);
  });

  it('knows what is late and what is assigned to an agent', () => {
    expect(isLate({ dueDate: '2026-12-01', status: 'todo' }, '2026-12-19')).toBe(true);
    expect(isLate({ dueDate: '2026-12-01', status: 'done' }, '2026-12-19')).toBe(false);
    expect(isLate({ dueDate: '2026-12-25', status: 'todo' }, '2026-12-19')).toBe(false);
    expect(isLate({ dueDate: undefined, status: 'todo' }, '2026-12-19')).toBe(false);
    expect(matchesTreeFilter(task('x', undefined, { assigneeAgentId: 'a1' }), { kind: 'all', agentId: 'a1' }, '2026-12-19')).toBe(true);
    expect(matchesTreeFilter(task('x', undefined, { assigneeAgentId: 'a2' }), { kind: 'all', agentId: 'a1' }, '2026-12-19')).toBe(false);
  });

  it('says how many sub-tasks a delete takes with it', () => {
    expect(deleteTaskPrompt({ key: 'K-1', title: 'Backend' }, 0)).toBe('Delete K-1 "Backend"? This cannot be undone.');
    expect(deleteTaskPrompt({ key: 'K-1', title: 'Backend' }, 1)).toContain('its 1 sub-task?');
    expect(deleteTaskPrompt({ key: 'K-1', title: 'Backend' }, 4)).toContain('its 4 sub-tasks?');
  });
});
