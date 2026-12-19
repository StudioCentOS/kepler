// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Goal, Task } from '../../../../shared/commandCenter';
import { deleteGoalPrompt, GoalsStrip } from './GoalsStrip';

let host: HTMLDivElement;
let root: Root;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const goals = [{ id: 'g1', projectId: 'p', title: 'Ship the beta', description: '', status: 'open', createdAt: '1' }] as unknown as Goal[];
const tasks = [
  { id: 't1', goalId: 'g1', status: 'done' },
  { id: 't2', goalId: 'g1', status: 'todo' },
] as unknown as Task[];

const render = (props: Partial<Parameters<typeof GoalsStrip>[0]> = {}): void => {
  act(() =>
    root.render(
      createElement(GoalsStrip, {
        goals,
        tasks,
        selectedId: '',
        onSelect: () => undefined,
        onCreate: async () => undefined,
        onUpdate: async () => undefined,
        onDelete: async () => undefined,
        onError: () => undefined,
        ...props,
      }),
    ),
  );
};

describe('goals strip', () => {
  it('shows each goal with done of total and a progress bar', () => {
    render();
    expect(host.textContent).toContain('Ship the beta');
    expect(host.textContent).toContain('1/2');
    expect(host.querySelector('[role="progressbar"]')?.getAttribute('aria-valuenow')).toBe('50');
  });

  it('selects a goal on click and clears the selection on a second click', () => {
    const onSelect = vi.fn();
    render({ onSelect });
    act(() => (host.querySelector('.kp-goal') as HTMLButtonElement).click());
    expect(onSelect).toHaveBeenCalledWith('g1');
    render({ onSelect, selectedId: 'g1' });
    act(() => (host.querySelector('.kp-goal') as HTMLButtonElement).click());
    expect(onSelect).toHaveBeenLastCalledWith('');
  });

  it('opens the edit row for the chosen goal with its status', () => {
    render({ selectedId: 'g1' });
    expect((host.querySelector('select[aria-label="Goal status"]') as HTMLSelectElement).value).toBe('open');
    expect(host.querySelector('button[aria-label="Delete goal Ship the beta"]')).toBeTruthy();
  });

  it('says that deleting keeps the cards', () => {
    expect(deleteGoalPrompt('Ship the beta')).toContain('cards stay');
  });
});
