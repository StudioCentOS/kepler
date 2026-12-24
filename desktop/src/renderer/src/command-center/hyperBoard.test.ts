import { describe, expect, it } from 'vitest';
import type { Task } from '../../../shared/commandCenter';
import { boardColumnWidths, buildLanes, filterBoard, nextStatus, cardNote, liveGroups } from './hyperBoard';

const task = (over: Partial<Task>): Task => ({
  id: 't',
  key: 'SAL-1',
  title: 'Fix login',
  description: '',
  projectId: 'p1',
  status: 'todo',
  priority: 'medium',
  dependencyTaskIds: [],
  linkedRunIds: [],
  evidence: [],
  events: [],
  createdBy: 'u',
  createdAt: '2026-12-14T00:00:00Z',
  updatedAt: '2026-12-14T00:00:00Z',
  ...over,
});

const names = {
  agents: [{ id: 'z', name: 'Zed' }, { id: 'a', name: 'Ada' }] as never[],
  projects: [{ id: 'p1', name: 'salernos' }] as never[],
};

describe('board filter', () => {
  const tasks = [task({ id: '1' }), task({ id: '2', projectId: 'p2', key: 'ER-9', title: 'Docs', assigneeAgentId: 'a' })];

  it('matches every given field, and the query against title or key', () => {
    expect(filterBoard(tasks, { projectId: 'p2' }).map((t) => t.id)).toEqual(['2']);
    expect(filterBoard(tasks, { agentId: 'a', query: 'er-9' }).map((t) => t.id)).toEqual(['2']);
    expect(filterBoard(tasks, { query: ' LOGIN ' }).map((t) => t.id)).toEqual(['1']);
    expect(filterBoard(tasks, { projectId: 'p1', agentId: 'a' })).toEqual([]);
  });
});

describe('board lanes', () => {
  it('orders agent lanes by name with unassigned last, and cards by priority then freshness', () => {
    const lanes = buildLanes(
      [
        task({ id: 'u' }),
        task({ id: 'z', assigneeAgentId: 'z' }),
        task({ id: 'low', assigneeAgentId: 'a', priority: 'low' }),
        task({ id: 'old', assigneeAgentId: 'a', priority: 'high' }),
        task({ id: 'new', assigneeAgentId: 'a', priority: 'high', updatedAt: '2026-12-14T01:00:00Z' }),
        task({ id: 'd', assigneeAgentId: 'a', status: 'done' }),
      ],
      'agent',
      names,
    );
    expect(lanes.map((l) => l.label)).toEqual(['Ada', 'Zed', 'Unassigned']);
    expect(lanes[0]!.cells.todo.map((t) => t.id)).toEqual(['new', 'old', 'low']);
    expect([lanes[0]!.total, lanes[0]!.done]).toEqual([4, 1]);
    expect(lanes[0]!.cells.blocked).toEqual([]);
  });

  it('keeps priority order and leaves out empty priorities', () => {
    const lanes = buildLanes([task({ priority: 'low' }), task({ priority: 'critical' })], 'priority', names);
    expect(lanes.map((l) => l.label)).toEqual(['Critical', 'Low']);
  });
});

it('stops at both ends of the board', () => {
  expect(nextStatus('backlog', -1)).toBeNull();
  expect(nextStatus('done', 1)).toBeNull();
  expect(nextStatus('in_progress', 1)).toBe('in_review');
});

describe('what a card says and what the Live view lists', () => {
  const event = (summary: string) => ({ id: summary, timestamp: '', actor: 'x', summary });
  const base = { blockedReason: undefined, events: [] as ReturnType<typeof event>[] };

  it('says nothing about its own creation, and says why it is blocked', () => {
    expect(cardNote({ ...base, status: 'todo', events: [event('Created task ZZ-1')] })).toBeUndefined();
    expect(cardNote({ ...base, status: 'todo', events: [event('Created task ZZ-1'), event('Moved to In review')] })).toBe('Moved to In review');
    expect(cardNote({ ...base, status: 'blocked', blockedReason: 'Waiting for the API key', events: [event('Moved to Blocked')] })).toBe('Waiting for the API key');
  });

  it('lists the work in progress apart from what waits for a person', () => {
    const task = (id: string, status: Task['status'], updatedAt: string) => ({ id, status, updatedAt }) as unknown as Task;
    const { working, waiting } = liveGroups([
      task('a', 'in_progress', '2026-12-19T10:00:00Z'),
      task('b', 'blocked', '2026-12-19T09:00:00Z'),
      task('c', 'in_review', '2026-12-19T11:00:00Z'),
      task('d', 'done', '2026-12-19T12:00:00Z'),
      task('e', 'in_progress', '2026-12-19T10:30:00Z'),
    ]);
    expect(working.map((t) => t.id)).toEqual(['e', 'a']);
    expect(waiting.map((t) => t.id)).toEqual(['c', 'b']);
  });
});

describe('boardColumnWidths', () => {
  it('gives the room of an empty column to the ones with cards, and to the one a card is being added to', () => {
    expect(boardColumnWidths(['in_review', 'in_review'], null).split(' ')).toEqual(['156px', '156px', '156px', '260px', '156px', '156px']);
    expect(boardColumnWidths(['in_review'], 'todo').split(' ')[1]).toBe('260px');
    expect(boardColumnWidths([], null)).toBe('repeat(6, 260px)');
  });
});
