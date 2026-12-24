// @vitest-environment jsdom
// The board belongs to the project chosen at the top: a card typed in the add form lands in that project.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Agent, Project, UserPublic } from '../../../../shared/commandCenter';
import { remember } from '../tabMemory';
import { HyperBoard } from './HyperBoard';

const projects = [
  { id: 'p1', key: 'ONE', name: 'One' },
  { id: 'p2', key: 'TWO', name: 'Two' },
] as unknown as Project[];

let host: HTMLDivElement;
let root: Root;

const settle = async (): Promise<void> => {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
};

const setValue = (element: HTMLInputElement | HTMLSelectElement, value: string): void => {
  const proto = element instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, 'value')?.set?.call(element, value);
  element.dispatchEvent(new Event(element instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
};

const render = async (onCreate: ReturnType<typeof vi.fn>): Promise<void> => {
  act(() =>
    root.render(
      createElement(HyperBoard, {
        tasks: [],
        projects,
        agents: [] as Agent[],
        members: [] as UserPublic[],
        projectId: 'p2',
        onMove: vi.fn(async () => undefined),
        onCreate,
        onUpdate: vi.fn(async () => undefined),
        onDelete: vi.fn(async () => undefined),
      }),
    ),
  );
  await settle();
};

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

describe('HyperBoard add form', () => {
  it('creates the card in the header project, with no project picker of its own', async () => {
    const onCreate = vi.fn(async () => 'n1');
    await render(onCreate);

    expect(host.querySelector('[aria-label="Filter by project"]')).toBeNull();
    expect(host.querySelector('[aria-label="New task project"]')).toBeNull();

    // The column's + is the one way to add on the board; no second field sits above it.
    expect(host.querySelector('[aria-label="New task title"]')).toBeNull();
    act(() => host.querySelector<HTMLButtonElement>('[aria-label="Add a card to Backlog"]')!.click());
    const input = host.querySelector<HTMLInputElement>('[aria-label="New card in Backlog"]')!;
    act(() => setValue(input, 'Write the release note'));
    act(() => void input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
    await settle();

    expect(onCreate).toHaveBeenCalledWith('p2', 'Write the release note', undefined, 'backlog');
  });
});
