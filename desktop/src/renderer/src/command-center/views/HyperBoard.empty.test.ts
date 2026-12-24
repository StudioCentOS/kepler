// @vitest-environment jsdom
// A workspace with no project opens the board on a way forward, not on a disabled form.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { remember } from '../tabMemory';
import { HyperBoard } from './HyperBoard';

let host: HTMLDivElement;
let root: Root;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

beforeEach(() => {
  // These are about one project's own board; the page opens on all of them.
  remember('board-open', 'board');
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const render = (projects: unknown[], onNewProject?: () => void): void => {
  const noop = async (): Promise<void> => undefined;
  act(() =>
    root.render(
      createElement(HyperBoard, {
        tasks: [],
        projects,
        agents: [],
        members: [],
        onMove: noop,
        onCreate: async () => 't1',
        onUpdate: noop,
        onDelete: noop,
        onNewProject,
      } as unknown as Parameters<typeof HyperBoard>[0]),
    ),
  );
};

describe('empty board', () => {
  it('offers to create the first project and opens the dialog', () => {
    const onNewProject = vi.fn();
    render([], onNewProject);
    const button = [...host.querySelectorAll('button')].find((b) => b.textContent?.includes('Create a project'));
    expect(button).toBeTruthy();
    act(() => button?.click());
    expect(onNewProject).toHaveBeenCalledTimes(1);
  });

  it('keeps the short hint when a project exists but has no cards', () => {
    render([{ id: 'p1', name: 'Alpha' }], vi.fn());
    expect(host.textContent).toContain('A fresh board');
    expect(host.textContent).not.toContain('Create a project');
  });
});

describe('board of one project', () => {
  const columns = ['Backlog', 'To do', 'In progress', 'In review', 'Blocked', 'Done'];
  const renderWith = (onCreate: (...args: unknown[]) => Promise<string>, tasks: unknown[] = []): void => {
    const noop = async (): Promise<void> => undefined;
    act(() =>
      root.render(
        createElement(HyperBoard, {
          tasks,
          projects: [
            { id: 'p1', name: 'Alpha' },
            { id: 'p2', name: 'Beta' },
          ],
          projectId: 'p1',
          agents: [],
          members: [],
          onMove: noop,
          onCreate,
          onUpdate: noop,
          onDelete: noop,
        } as unknown as Parameters<typeof HyperBoard>[0]),
      ),
    );
  };

  it('shows every column even with no card, and no second project picker', () => {
    renderWith(async () => 't1');
    const heads = [...host.querySelectorAll('.kp-hb-colname')].map((el) => el.textContent ?? '');
    for (const name of columns) expect(heads.some((text) => text.includes(name))).toBe(true);
    // The only select is the grouping one: there is no second project picker.
    expect([...host.querySelectorAll('select')].every((select) => select.closest('.kp-hb-group'))).toBe(true);
    expect(host.textContent).toContain('Alpha');
  });

  it('shows only the cards of the header project', () => {
    const task = (id: string, projectId: string): unknown => ({
      id, key: id.toUpperCase(), title: `card ${id}`, projectId, status: 'todo', priority: 'medium', events: [], updatedAt: '2026-12-19T10:00:00Z', createdAt: '2026-12-19T10:00:00Z',
    });
    renderWith(async () => 't1', [task('a1', 'p1'), task('b1', 'p2')]);
    expect(host.textContent).toContain('card a1');
    expect(host.textContent).not.toContain('card b1');
  });

  it('creates a card in the column whose plus was pressed', async () => {
    const onCreate = vi.fn(async () => 't1');
    renderWith(onCreate);
    const plus = host.querySelector<HTMLButtonElement>('button[aria-label="Add a card to In progress"]');
    act(() => plus?.click());
    const input = host.querySelector<HTMLInputElement>('input[aria-label="New card in In progress"]')!;
    await act(async () => {
      const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
      setValue.call(input, 'Wire the login');
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => {
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    });
    expect(onCreate).toHaveBeenCalledWith('p1', 'Wire the login', undefined, 'in_progress');
  });
});
