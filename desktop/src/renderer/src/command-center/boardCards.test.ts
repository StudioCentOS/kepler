import { describe, expect, it } from 'vitest';
import type { Task } from '../../../shared/commandCenter';
import { cardElementId, placeCards } from './boardCards';

const task = (id: string, status: Task['status'], title = `Card ${id}`): Task =>
  ({ id, key: `ZZ-${id}`, title, status, projectId: 'p', priority: 'medium', description: '', dependencyTaskIds: [], linkedRunIds: [], evidence: [], events: [], createdAt: '', updatedAt: '' }) as unknown as Task;

describe('cards on the whiteboard', () => {
  it('makes one section per status and one note per card, under its own section', () => {
    const out = placeCards([], [task('1', 'todo'), task('2', 'todo'), task('3', 'done')]);
    expect(out.filter((el) => el.type === 'section').map((el) => el.text)).toEqual(['Backlog', 'To do', 'In progress', 'In review', 'Blocked', 'Done']);
    const notes = out.filter((el) => el.id.startsWith('card:'));
    expect(notes).toHaveLength(3);
    const todo = out.find((el) => el.id === 'lane:todo:p0')!;
    const [a, b] = notes.filter((n) => n.text.includes('Card 1') || n.text.includes('Card 2'));
    expect(a.x).toBeGreaterThanOrEqual(todo.x);
    expect(b.y).toBeGreaterThan(a.y);
    expect(todo.h).toBeGreaterThanOrEqual(b.y + b.h - todo.y);
    expect(a.color).toBe('blue');
  });

  it('lists a column from the oldest card to the newest, whatever order the cards come in', () => {
    const out = placeCards([], [task('3', 'todo'), task('1', 'todo'), task('2', 'todo')]);
    const ys = ['card:1', 'card:2', 'card:3'].map((id) => out.find((el) => el.id === id)!.y);
    expect(ys).toEqual([...ys].sort((a, b) => a - b));
    expect(new Set(ys).size).toBe(3);
  });

  it('is idempotent and keeps a card where a person put it', () => {
    const tasks = [task('1', 'todo')];
    const first = placeCards([], tasks);
    const moved = first.map((el) => (el.id === cardElementId(tasks[0]) ? { ...el, x: 900, y: 700 } : el));
    const again = placeCards(moved, tasks);
    expect(again).toHaveLength(first.length);
    expect(again.find((el) => el.id === cardElementId(tasks[0]))).toMatchObject({ x: 900, y: 700 });
    expect(placeCards(again, tasks)).toEqual(again);
  });

  it('follows a card that changed status and title, without moving it', () => {
    const first = placeCards([], [task('1', 'todo')]);
    const out = placeCards(first, [task('1', 'done', 'Renamed')]);
    const note = out.find((el) => el.id === 'card:1')!;
    expect(note.text).toContain('Renamed');
    expect(note.color).toBe('green');
    expect(note.x).toBe(first.find((el) => el.id === 'card:1')!.x);
  });

  it('puts a new card under the last one of its column and stays on its own page', () => {
    const first = placeCards([], [task('1', 'todo')]);
    const out = placeCards(first, [task('1', 'todo'), task('2', 'todo')]);
    const [one, two] = ['card:1', 'card:2'].map((id) => out.find((el) => el.id === id)!);
    expect(two.y).toBeGreaterThan(one.y + one.h - 1);
    const other = placeCards(first, [task('9', 'todo')], 'p1');
    expect(other.filter((el) => el.page === 'p1').length).toBeGreaterThan(0);
    expect(other.filter((el) => el.page === undefined).length).toBe(first.length);
  });
});
