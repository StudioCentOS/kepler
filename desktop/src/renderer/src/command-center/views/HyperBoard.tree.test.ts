// @vitest-environment jsdom
// The board as a tree: parents are the cards, their descendants live inside, and every view reads
// the same tasks.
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
  localStorage.clear();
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

const card = (id: string, title: string, parentId?: string, over: Record<string, unknown> = {}) => ({
  id, key: `P-${id}`, title, description: '', projectId: 'p1', status: 'todo', priority: 'medium', parentId, position: Number(id) * 1024,
  dependencyTaskIds: [], linkedRunIds: [], evidence: [], events: [], createdAt: `2026-12-19T10:00:0${id}Z`, updatedAt: '2026-12-19T10:00:00Z', ...over,
});
// Backend(1) > API(2) > Auth(3) ; Backend > Database(4, blocked) ; Frontend(5) ; JWT(6, done) under Auth
const tasks = [
  card('1', 'Backend', undefined, { status: 'in_progress' }),
  card('2', 'API', '1'),
  card('3', 'Auth', '2'),
  card('6', 'JWT', '3', { status: 'done' }),
  card('4', 'Database', '1', { status: 'blocked', blockedReason: 'Needs a database' }),
  card('5', 'Frontend'),
];

const noop = async (): Promise<void> => undefined;
const render = (props: Record<string, unknown> = {}) => {
  const onCreate = vi.fn(async () => 'new');
  const onMoveTask = vi.fn(noop);
  act(() =>
    root.render(
      createElement(HyperBoard, {
        tasks, projects: [{ id: 'p1', name: 'Alpha' }], agents: [], members: [],
        onMove: noop, onCreate, onUpdate: noop, onDelete: noop, onMoveTask, ...props,
      } as unknown as Parameters<typeof HyperBoard>[0]),
    ),
  );
  return { onCreate, onMoveTask };
};
const click = (el: Element | null): void => void act(() => (el as HTMLElement).click());
const titles = (selector: string): string[] => [...host.querySelectorAll(selector)].map((el) => el.textContent ?? '');
const button = (label: string): HTMLButtonElement => host.querySelector(`button[aria-label="${label}"]`) as HTMLButtonElement;
const pick = (label: string, value: string): void => {
  // The filter opens in a popover on the body; the rest is inside the board.
  const select = document.querySelector(`select[aria-label="${label}"]`) as HTMLSelectElement;
  const set = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value')!.set!;
  act(() => {
    set.call(select, value);
    select.dispatchEvent(new Event('change', { bubbles: true }));
  });
};

describe('board as a tree', () => {
  it('shows the top-level cards, with the progress of the leaves and the sub-tasks folded', () => {
    render();
    expect(titles('.kp-hb-card > .kp-hb-title').sort()).toEqual(['Backend', 'Frontend']);
    const toggle = host.querySelector('.kp-hb-kidstoggle') as HTMLElement;
    expect(toggle.textContent).toContain('4 sub-tasks');
    expect(toggle.textContent).toContain('1/2');
    expect(host.querySelector('.kp-tn-list')).toBeNull();
  });

  it('opens a branch at any depth and remembers it', () => {
    render();
    click(host.querySelector('.kp-hb-kidstoggle'));
    expect(titles('.kp-tn-title')).toEqual(['API', 'Database']);
    click(button('Expand P-2'));
    click(button('Expand P-3'));
    expect(titles('.kp-tn-title')).toEqual(['API', 'Auth', 'JWT', 'Database']);
    expect(JSON.parse(localStorage.getItem('kepler.board.expanded') ?? '[]').sort()).toEqual(['1', '2', '3']);
    click(button('Collapse P-2'));
    expect(titles('.kp-tn-title')).toEqual(['API', 'Database']);
  });

  it('keeps the hierarchy when a filter shows only what is blocked', () => {
    render();
    click([...host.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Filter')!);
    pick('Show', 'blocked');
    expect(titles('.kp-hb-card > .kp-hb-title')).toEqual(['Backend']);
    expect(titles('.kp-tn-title')).toEqual(['Database']);
  });

  it('gives a sub-task its own status without opening the card', () => {
    const onMove = vi.fn(noop);
    render({ onMove });
    click(host.querySelector('.kp-hb-kidstoggle'));
    pick('Status of P-2', 'in_review');
    expect(onMove).toHaveBeenCalledWith('2', 'in_review');
  });

  it('adds a sub-task under any row', () => {
    const { onCreate } = render();
    click(host.querySelector('.kp-hb-kidstoggle'));
    click(button('Add a sub-task to P-2'));
    const input = host.querySelector('input[aria-label="New sub-task of P-2"]') as HTMLInputElement;
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
    act(() => {
      set.call(input, 'Rate limiting');
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    act(() => (input.form as HTMLFormElement).requestSubmit());
    expect(onCreate).toHaveBeenCalledWith('p1', 'Rate limiting', '2');
  });

  it('opens one card as its own board of its children', () => {
    render();
    click(button('Open P-1 as its own board'));
    expect(host.querySelector('.kp-hb-crumbs')?.textContent).toContain('Backend');
    expect(titles('.kp-hb-card > .kp-hb-title').sort()).toEqual(['API', 'Database']);
    click(host.querySelector('.kp-hb-crumbs button'));
    expect(titles('.kp-hb-card > .kp-hb-title').sort()).toEqual(['Backend', 'Frontend']);
  });

  it('puts a card typed in a focused board under the focused card', () => {
    const { onCreate } = render();
    click(button('Open P-1 as its own board'));
    click(button('Add a card to To do'));
    const input = host.querySelector('input[aria-label="New card in To do"]') as HTMLInputElement;
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
    act(() => {
      set.call(input, 'Queue');
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    act(() => void input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
    expect(onCreate).toHaveBeenLastCalledWith('p1', 'Queue', '1', 'todo');
  });
});

describe('columns', () => {
  it('keeps the six columns alike, whatever they hold and while a card is typed', () => {
    render({ tasks: [] });
    click(button('Add a card to Backlog'));
    expect(host.querySelector('.kp-hb-cell .kp-hb-quick')).not.toBeNull();
    expect(host.querySelector('.kp-hb-head .kp-hb-quick')).toBeNull();
    const heads = [...host.querySelectorAll('.kp-hb-head > span')];
    expect(heads).toHaveLength(6);
    for (const node of [host.querySelector('.kp-hb-head'), host.querySelector('.kp-hb-cells'), ...heads]) {
      expect(node?.getAttribute('style')).toBeNull();
      expect(node?.className).not.toContain('is-folded');
    }
  });
});

describe('tree view', () => {
  const tree = (): void => click([...host.querySelectorAll('.kp-hb-seg button')].find((b) => b.textContent === 'Tree') as HTMLElement);

  it('lists every task as an indented tree and expands it all', () => {
    render();
    tree();
    expect(host.querySelectorAll('[role="treeitem"]').length).toBe(2);
    click([...host.querySelectorAll('.kp-tn-tools button')].find((b) => b.textContent === 'Expand all') as HTMLElement);
    expect(host.querySelectorAll('[role="treeitem"]').length).toBe(6);
    expect((host.querySelector('[aria-level="4"] .kp-tn-title') as HTMLElement).textContent).toBe('JWT');
  });

  it('drops a row onto another to nest it, and keeps loops out', () => {
    const { onMoveTask } = render();
    tree();
    click([...host.querySelectorAll('.kp-tn-tools button')].find((b) => b.textContent === 'Expand all') as HTMLElement);
    const row = (title: string): HTMLElement => [...host.querySelectorAll('.kp-tn-row')].find((r) => r.querySelector('.kp-tn-title')?.textContent === title) as HTMLElement;
    const drag = (type: string, el: HTMLElement): void => {
      const event = new Event(type, { bubbles: true, cancelable: true });
      Object.assign(event, { dataTransfer: { setData: () => undefined, effectAllowed: '' }, clientY: 0 });
      act(() => void el.dispatchEvent(event));
    };
    // Frontend goes inside API.
    drag('dragstart', row('Frontend'));
    drag('dragover', row('API'));
    drag('drop', row('API'));
    expect(onMoveTask).toHaveBeenCalledWith('5', { parentId: '2' });
    // Backend cannot go inside its own descendant.
    drag('dragstart', row('Backend'));
    drag('dragover', row('JWT'));
    drag('drop', row('JWT'));
    expect(onMoveTask).toHaveBeenCalledTimes(1);
  });

  it('says how many sub-tasks a delete takes with it', () => {
    render();
    tree();
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    click(button('Delete P-1'));
    expect(confirm).toHaveBeenCalledWith(expect.stringContaining('its 4 sub-tasks'));
    confirm.mockRestore();
  });
});
