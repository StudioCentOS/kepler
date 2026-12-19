// @vitest-environment jsdom
// The drawer reads a card's real children, offers only parents that cannot make a loop, and says
// what deleting takes with it.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Task } from '../../../../shared/commandCenter';
import { CardDrawer } from './CardDrawer';

const card = (id: string, parentId?: string, status = 'todo'): Task =>
  ({ id, key: `K-${id}`, title: `card ${id}`, description: '', projectId: 'p1', status, priority: 'medium', parentId, position: 0, dependencyTaskIds: [], linkedRunIds: [], evidence: [], events: [], createdBy: 'u', createdAt: `2026-12-19T10:00:0${id}Z`, updatedAt: '2026-12-19T10:00:00Z' }) as unknown as Task;

// 1 > 2 > 3 (done), 1 > 4 ; 5 on its own, and 9 in another project
const tasks = [card('1'), card('2', '1'), card('3', '2', 'done'), card('4', '1'), card('5'), { ...card('9'), projectId: 'p2' } as Task];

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

const render = (task: Task, onReparent = vi.fn(async () => undefined)) => {
  act(() =>
    root.render(
      createElement(CardDrawer, {
        task, tasks, agents: [], members: [], projectName: 'Alpha', age: () => '1m',
        onUpdate: async () => undefined, onDelete: async () => undefined, onSplit: async () => undefined,
        onOpen: () => undefined, onClose: () => undefined, onReparent,
      }),
    ),
  );
  return onReparent;
};

describe('card drawer tree', () => {
  it('lists the real children with the progress of the leaves', () => {
    render(tasks[0]);
    expect(host.querySelector('h4')?.textContent).toContain('1/2');
    expect([...host.querySelectorAll('.kp-hb-subs li')].map((li) => li.textContent)).toEqual(['K-2 card 2', 'K-4 card 4']);
  });

  it('offers as parent only cards of its project that are not below it', () => {
    render(tasks[1]);
    const options = [...host.querySelectorAll('select[aria-label="Parent"] option')].map((o) => o.textContent);
    expect(options).toEqual(['None (top level)', 'K-1 card 1', 'K-4 card 4', 'K-5 card 5']);
  });

  it('moves the card when another parent is chosen, or to the top level', () => {
    const onReparent = render(tasks[1]);
    const select = host.querySelector('select[aria-label="Parent"]') as HTMLSelectElement;
    const set = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value')!.set!;
    act(() => {
      set.call(select, '5');
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    expect(onReparent).toHaveBeenCalledWith('2', '5');
    act(() => {
      set.call(select, '');
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    expect(onReparent).toHaveBeenLastCalledWith('2', undefined);
  });

  it('names the sub-cards a delete takes with it', () => {
    render(tasks[0]);
    expect((host.querySelector('.kp-hb-delete') as HTMLButtonElement).textContent?.trim()).toBe('Delete card');
    act(() => (host.querySelector('.kp-hb-delete') as HTMLButtonElement).click());
    expect((host.querySelector('.kp-hb-delete') as HTMLButtonElement).textContent).toContain('and its 3 sub-cards');
  });
});
