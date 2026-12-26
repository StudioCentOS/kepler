import { describe, expect, it } from 'vitest';
import type { Project, Task } from '../../../shared/commandCenter';
import { everyBoard, everyColumn, stuckWord } from './everyProject';

const NOW = Date.parse('2026-12-24T12:00:00Z');
const project = (id: string, status: Project['status'] = 'active'): Project => ({ id, name: `Project ${id}`, status }) as Project;
const task = (id: string, over: Partial<Task> = {}): Task =>
  ({ id, key: id, title: `Card ${id}`, projectId: 'a', status: 'todo', priority: 'medium', evidence: [], events: [], updatedAt: '2026-12-24T10:00:00Z', ...over }) as Task;

describe('the column of a card', () => {
  it('waits for the owner only when the owner is the one who must decide', () => {
    expect(everyColumn(task('1', { status: 'blocked', blockedBy: 'owner' }))).toBe('yours');
    expect(everyColumn(task('1', { status: 'blocked', blockedBy: 'worker' }))).toBe('todo');
    expect(everyColumn(task('1', { status: 'blocked' }))).toBe('todo');
    expect(stuckWord(task('1', { status: 'blocked' }))).toBe('Stopped');
  });
  it('is finished only with a proof', () => {
    expect(everyColumn(task('1', { status: 'done', evidence: ['12 of 12'] }))).toBe('done');
    expect(everyColumn(task('1', { status: 'done' }))).toBe('doing');
    expect(stuckWord(task('1', { status: 'done' }))).toBe('No proof yet');
  });
});

describe('the board over every project', () => {
  const projects = [project('a'), project('b'), project('old', 'archived')];
  it('shows three decisions a day and says how many come after', () => {
    const waiting = ['1', '2', '3', '4', '5'].map((id) => task(id, { status: 'blocked', blockedBy: 'owner', priority: id === '5' ? 'critical' : 'low' }));
    const board = everyBoard(waiting, projects, [], NOW);
    expect(board.yours).toHaveLength(3);
    expect(board.yours[0]?.id).toBe('5');
    expect(board.later).toBe(2);
    expect(board.counts.yours).toBe(5);
  });
  it('never hides a question that stops a run, and gives it the room of a card', () => {
    const asks = [1, 2, 3, 4].map((n) => ({ id: `q${n}`, title: `Question ${n}`, detail: '', at: '' }));
    const board = everyBoard([task('1', { status: 'blocked', blockedBy: 'owner' })], projects, asks, NOW);
    expect(board.asks).toHaveLength(4);
    expect(board.yours).toHaveLength(0);
    expect(board.later).toBe(1);
  });
  it('groups by project, leaves archived projects out and drops what finished long ago', () => {
    const board = everyBoard(
      [
        task('1', { projectId: 'a' }),
        task('2', { projectId: 'b', priority: 'high' }),
        task('3', { projectId: 'old' }),
        task('4', { status: 'done', evidence: ['ok'], updatedAt: '2026-12-01T10:00:00Z' }),
        task('5', { status: 'done', evidence: ['ok'] }),
      ],
      projects,
      [],
      NOW,
    );
    expect(board.todo.map((group) => group.project.id)).toEqual(['b', 'a']);
    expect(board.counts).toEqual({ yours: 0, doing: 0, todo: 2, done: 1 });
  });
  it('puts what a worker holds now before what only says it is in progress', () => {
    const board = everyBoard(
      [
        task('unproven', { status: 'done', updatedAt: '2026-12-24T11:59:30Z' }),
        task('old', { status: 'in_progress', updatedAt: '2026-12-24T11:59:00Z' }),
        task('live', { status: 'in_progress', controlPlaneTaskId: 't', updatedAt: '2026-12-24T09:00:00Z' }),
      ],
      projects,
      [],
      NOW,
    );
    expect(board.doing[0]?.tasks.map((item) => item.id)).toEqual(['live', 'old', 'unproven']);
  });
  it('does not count stopped work as in progress', () => {
    const board = everyBoard([task('1', { status: 'blocked', blockedBy: 'worker' }), task('2', { status: 'in_progress' })], projects, [], NOW);
    expect(board.counts).toEqual({ yours: 0, doing: 1, todo: 1, done: 0 });
  });
  it('finds a card by the name of its project', () => {
    expect(everyBoard([task('1'), task('2', { projectId: 'b' })], projects, [], NOW, 'project b').counts.todo).toBe(1);
  });
});
