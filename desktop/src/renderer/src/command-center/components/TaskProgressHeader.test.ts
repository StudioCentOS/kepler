// @vitest-environment jsdom
import { createElement } from 'react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import {
  TaskProgressHeader,
  summarizeTaskProgress,
  taskProgressLabel,
  type TaskProgressItem,
} from './TaskProgressHeader';

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

function render(tasks: TaskProgressItem[]): void {
  act(() => root.render(createElement(TaskProgressHeader, { tasks })));
}

const TASKS: TaskProgressItem[] = [
  { taskId: 't1', title: ' orders accept a discount code ', status: 'done' },
  { taskId: 't2', title: 'cart totals', status: 'running' },
  { taskId: 't3', title: 'checkout copy', status: 'failed' },
];

describe('TaskProgressHeader', () => {
  it('draws nothing until a plan has dispatched tasks', () => {
    render([]);
    expect(container.querySelector('.kp-task-progress')).toBeNull();
    expect(container.textContent).toBe('');
  });

  it('draws nothing for a comparison, whose columns already list the same tasks', () => {
    render([
      { taskId: 't1', title: 'notes', status: 'done', model: 'a-free' },
      { taskId: 't2', title: 'notes', status: 'running', model: 'b-free' },
    ]);
    expect(container.querySelector('.kp-task-progress')).toBeNull();
  });

  it('shows the done/total count and each task with its status', () => {
    render(TASKS);
    expect(container.textContent).toContain('Task progress');
    expect(container.textContent).toContain('1 of 3 done · 1 failed');
    expect(container.textContent).toContain('orders accept a discount code');
    expect(container.textContent).toContain('cart totals');
    expect(container.textContent).toContain('checkout copy');

    const pills = Array.from(container.querySelectorAll('.kp-decision-status'));
    expect(pills.map((pill) => pill.getAttribute('data-status'))).toEqual(['done', 'running', 'failed']);
    expect(pills.map((pill) => pill.textContent)).toEqual(['Done', 'Working', 'Failed']);

    const bar = container.querySelector('[role="progressbar"]');
    expect(bar?.getAttribute('aria-valuenow')).toBe('1');
    expect(bar?.getAttribute('aria-valuemax')).toBe('3');
  });

  it('moves with the tasks its caller polls in', () => {
    render([{ taskId: 't1', title: 'orders', status: 'running' }]);
    expect(container.textContent).toContain('0 of 1 done');

    render([{ taskId: 't1', title: 'orders', status: 'done' }]);
    expect(container.textContent).toContain('1 of 1 done');
    expect(container.querySelector('[role="progressbar"]')?.getAttribute('aria-valuenow')).toBe('1');
  });
});

describe('summarizeTaskProgress', () => {
  it('counts only done as done and names failures apart', () => {
    expect(summarizeTaskProgress(TASKS)).toEqual({ done: 1, failed: 1, total: 3, label: '1 of 3 done · 1 failed' });
    expect(summarizeTaskProgress([])).toEqual({ done: 0, failed: 0, total: 0, label: '0 of 0 done' });
    expect(
      summarizeTaskProgress([{ taskId: 't1', title: 'x', status: 'review' }]),
    ).toEqual({ done: 0, failed: 0, total: 1, label: '0 of 1 done' });
  });

  it('labels statuses like the plan card, humanizing unknown ones', () => {
    expect(taskProgressLabel('in_progress')).toBe('Working');
    expect(taskProgressLabel('in_review')).toBe('In review');
    expect(taskProgressLabel('awaiting_approval')).toBe('awaiting approval');
  });
});
