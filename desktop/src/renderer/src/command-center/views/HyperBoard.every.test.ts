// @vitest-environment jsdom
// The task board opens on every project at once, and each thing there leads where it is dealt with.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import type { Project, Task } from '../../../../shared/commandCenter';
import { forgetTab } from '../tabMemory';
import { HyperBoard } from './HyperBoard';

let host: HTMLDivElement;
let root: Root;
const calls = { onMove: vi.fn(async () => undefined), onCreate: vi.fn(async () => 'new'), onOpenProject: vi.fn(), onOpenAsks: vi.fn(), onOpenNotes: vi.fn() };

const project = (id: string, name: string): Project => ({ id, name, status: 'active' }) as Project;
const task = (id: string, projectId: string, over: Partial<Task>): Task =>
  ({ id, key: id, title: `Card ${id}`, projectId, status: 'todo', priority: 'medium', evidence: [], events: [], linkedRunIds: [], dependencyTaskIds: [], createdAt: new Date().toISOString(), updatedAt: new Date().toISOString(), ...over }) as Task;
const button = (text: string): HTMLButtonElement => {
  const found = [...host.querySelectorAll('button')].find((item) => item.textContent?.includes(text));
  if (!found) throw new Error(`No button ${text}`);
  return found;
};
const column = (id: string): HTMLElement => host.querySelector(`[data-column="${id}"]`) as HTMLElement;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  forgetTab();
  vi.clearAllMocks();
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
  const props = {
    tasks: [
      task('1', 'a', { status: 'blocked', blockedBy: 'owner', blockedReason: 'Shall it go online?' }),
      task('2', 'a', {}),
      task('3', 'b', {}),
      task('4', 'b', {}),
      task('5', 'b', {}),
      task('6', 'b', { status: 'done', evidence: ['15 of 15 checks'] }),
      task('7', 'b', { sourceProvider: 'er0s', sourceUrl: 'https://example.com/7', status: 'in_progress' }),
    ],
    projects: [project('a', 'Alpha'), project('b', 'Beta')],
    projectId: 'a',
    agents: [],
    members: [],
    asks: [{ id: 'q', title: 'A question', detail: 'Alpha', at: '' }],
    onUpdate: async () => undefined,
    onDelete: async () => undefined,
    ...calls,
  } as unknown as Parameters<typeof HyperBoard>[0];
  act(() => root.render(createElement(HyperBoard, props)));
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

it('puts every project in four columns', () => {
  expect(column('yours').textContent).toContain('Shall it go online?');
  expect(column('yours').textContent).toContain('A question');
  expect(column('todo').textContent).toContain('Alpha');
  expect(column('todo').textContent).toContain('1 more in Beta');
  expect(column('done').textContent).toContain('15 of 15 checks');
  expect(column('doing').querySelector('a')?.getAttribute('href')).toBe('https://example.com/7');
});

it('gives a yes back to the agents and opens what asks for an answer', () => {
  act(() => button('Yes, go on').click());
  expect(calls.onMove).toHaveBeenCalledWith('1', 'todo');
  act(() => button('A question').click());
  expect(calls.onOpenAsks).toHaveBeenCalled();
});

it('opens the board of a project from its name, with its notes one press away', () => {
  act(() => button('1 more in Beta').click());
  expect(calls.onOpenProject).toHaveBeenCalledWith('b');
  expect(host.querySelector('.kp-ev')).toBeNull();
  act(() => button('Notes').click());
  expect(calls.onOpenNotes).toHaveBeenCalled();
});

it('adds a card to the chosen project', () => {
  const input = host.querySelector('[aria-label="New card"]') as HTMLInputElement;
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, 'Buy the domain');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  act(() => (host.querySelector('[aria-label="Add the card"]') as HTMLButtonElement).click());
  expect(calls.onCreate).toHaveBeenCalledWith('a', 'Buy the domain');
});
