// @vitest-environment jsdom
// Goals on the board: choosing one narrows the cards, and a card typed in meanwhile joins it.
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

const card = (id: string, goalId?: string) => ({
  id, key: `P-${id}`, title: `card ${id}`, description: '', projectId: 'p1', status: 'todo', priority: 'medium',
  goalId, dependencyTaskIds: [], linkedRunIds: [], evidence: [], events: [], createdAt: '2026-12-19T10:00:00Z', updatedAt: '2026-12-19T10:00:00Z',
});
const goal = { id: 'g1', projectId: 'p1', title: 'Ship the beta', description: '', status: 'open', cardCount: 1, doneCount: 0, createdAt: '1', updatedAt: '1' };

const render = (onCreate = vi.fn(async () => 'new')): typeof onCreate => {
  const noop = async (): Promise<void> => undefined;
  act(() =>
    root.render(
      createElement(HyperBoard, {
        tasks: [card('a', 'g1'), card('b')],
        projects: [{ id: 'p1', name: 'Alpha' }],
        agents: [],
        members: [],
        goals: [goal],
        onCreateGoal: noop,
        onUpdateGoal: noop,
        onDeleteGoal: noop,
        onMove: noop,
        onCreate,
        onUpdate: noop,
        onDelete: noop,
      } as unknown as Parameters<typeof HyperBoard>[0]),
    ),
  );
  return onCreate;
};

const cards = (): string[] => [...host.querySelectorAll('.kp-hb-title')].map((el) => el.textContent ?? '');

describe('board goals', () => {
  it('shows every card until a goal is chosen, then only that goal', () => {
    render();
    expect(cards().sort()).toEqual(['card a', 'card b']);
    act(() => (host.querySelector('.kp-goal') as HTMLButtonElement).click());
    expect(cards()).toEqual(['card a']);
    act(() => (host.querySelector('.kp-goal') as HTMLButtonElement).click());
    expect(cards().sort()).toEqual(['card a', 'card b']);
  });

  it('puts a new card into the chosen goal, and into none when none is chosen', () => {
    const onCreate = render();
    const type = (text: string): void => {
      act(() => (host.querySelector('button[aria-label="Add a card to Backlog"]') as HTMLButtonElement).click());
      const input = host.querySelector('input[aria-label="New card in Backlog"]') as HTMLInputElement;
      const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
      act(() => {
        set.call(input, text);
        input.dispatchEvent(new Event('input', { bubbles: true }));
      });
      act(() => void input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
      act(() => void input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
    };
    type('Plain card');
    expect(onCreate).toHaveBeenLastCalledWith('p1', 'Plain card', undefined, 'backlog');
    act(() => (host.querySelector('.kp-goal') as HTMLButtonElement).click());
    type('Goal card');
    expect(onCreate).toHaveBeenLastCalledWith('p1', 'Goal card', undefined, 'backlog', 'g1');
  });
});
