// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

const runAction = vi.hoisted(() => vi.fn(async () => 'p1'));
vi.mock('../appActions', async (orig) => {
  const actual = await orig<typeof import('../appActions')>();
  return { ...actual, runAction };
});

const reportAppChanges = vi.hoisted(() => vi.fn(async (_turn: string, _state: string) => ({ first: true })));
const getStoreMcpServers = vi.hoisted(() => vi.fn(async () => ({ servers: [{ slug: 'db', name: 'Database', transport: 'stdio', command: 'npx db-mcp' }] })));
vi.mock('../apiClient', () => ({ api: { reportAppChanges, getStoreMcpServers, getStorePlugins: async () => ({ plugins: [] }) } }));

const { AppActionCard } = await import('./AppActionCard');

let host: HTMLDivElement;
let root: Root;
const settle = async (): Promise<void> => {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
};

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  localStorage.clear();
  runAction.mockClear();
  reportAppChanges.mockClear();
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe('AppActionCard', () => {
  const page = { turnId: 'shared', actions: [{ do: 'set_theme' as const, theme: 'light' as const }], projects: [], verticals: [], onDone: vi.fn() };

  it('leaves the changes to the window that took them first', async () => {
    reportAppChanges.mockResolvedValueOnce({ first: false });
    act(() => root.render(createElement(AppActionCard, page)));
    await settle();
    expect(runAction).not.toHaveBeenCalled();
    expect(host.querySelector('button')?.textContent).toBe('Make these changes');
  });

  it('shows as made what another device made, and makes them when the server cannot say', async () => {
    act(() => root.render(createElement(AppActionCard, { ...page, autoRun: false, made: true })));
    await settle();
    expect(host.textContent).toContain('1 change made');
    expect(host.querySelector('button')).toBeNull();
    reportAppChanges.mockRejectedValueOnce(new Error('404'));
    act(() => root.render(createElement(AppActionCard, { ...page, turnId: 'other', key: 'other' })));
    await settle();
    expect(runAction).toHaveBeenCalledTimes(1);
    expect(reportAppChanges.mock.calls.map((call) => call[1])).toEqual(['taken', 'done']);
  });

  it('runs a chat-authorized action directly, with no click', async () => {
    const onDone = vi.fn();
    act(() =>
      root.render(
        createElement(AppActionCard, {
          turnId: 't1',
          actions: [{ do: 'create_project', name: 'shop', agents: ['Frontend Engineering'] }],
          projects: [],
          verticals: [],
          onDone,
        }),
      ),
    );
    await settle();
    expect(runAction).toHaveBeenCalledWith({ do: 'create_project', name: 'shop', agents: ['Frontend Engineering'] }, [], []);
    expect(onDone).toHaveBeenCalledWith('p1');
    expect(host.querySelector('button')).toBeNull();
    expect(localStorage.getItem('kepler.actions.done')).toContain('t1');
  });

  it('runs ordinary automations through the Orchestrator and waits only for human-first ones', async () => {
    const onDone = vi.fn();
    const actions = [
      { do: 'add_automation' as const, project: 'shop', name: 'Sweep', prompt: 'look', human_first: false },
      { do: 'add_automation' as const, project: 'shop', name: 'Check', prompt: 'look', human_first: true },
    ];
    act(() => root.render(createElement(AppActionCard, { turnId: 't2', actions, projects: [], verticals: [], onDone })));
    await settle();
    expect(runAction).toHaveBeenCalledTimes(1);
    expect(runAction).toHaveBeenCalledWith(actions[0], [], []);
    const button = host.querySelector('button');
    expect(button?.textContent).toBe('Confirm');
    act(() => button!.click());
    await settle();
    expect(runAction).toHaveBeenCalledTimes(2);
    expect(onDone).toHaveBeenCalledWith('p1');
    expect(host.querySelector('button')).toBeNull();
  });

  it('waits for a click when the answer is not new, then runs everything', async () => {
    act(() =>
      root.render(
        createElement(AppActionCard, {
          turnId: 'old',
          autoRun: false,
          actions: [{ do: 'add_note', project: 'shop', for: 'project', title: 'A', text: 'text of A' }],
          projects: [],
          verticals: [],
          onDone: vi.fn(),
        }),
      ),
    );
    await settle();
    expect(runAction).not.toHaveBeenCalled();
    expect(host.textContent).toContain('1 change to make');
    expect(host.textContent).not.toContain('text of A is not shown');
    const button = host.querySelector('button') as HTMLButtonElement;
    expect(button.textContent).toContain('Make these changes');
    act(() => button.click());
    await settle();
    expect(runAction).toHaveBeenCalledTimes(1);
    expect(host.textContent).toContain('1 change made');
  });

  it('says how many changes were left out by the limit', async () => {
    act(() =>
      root.render(
        createElement(AppActionCard, {
          turnId: 'big',
          autoRun: false,
          skipped: 3,
          actions: [{ do: 'add_note', project: 'shop', for: 'project', title: 'A', text: 't' }],
          projects: [],
          verticals: [],
          onDone: vi.fn(),
        }),
      ),
    );
    expect(host.textContent).toContain('3 more changes were left out');
  });

  const equip = (give: string[]) => ({ ...page, turnId: give.join() + 'x', actions: [{ do: 'equip_agent' as const, agent: 'QA', give, take: [] }] });

  it('asks before an agent gets a server, and names the program that will start', async () => {
    act(() => root.render(createElement(AppActionCard, equip(['Database']))));
    await settle();
    expect(runAction).not.toHaveBeenCalled();
    expect(host.textContent).toContain('npx db-mcp');
    expect(host.querySelector('button')?.textContent).toBe('Confirm');
    act(() => host.querySelector('button')!.click());
    await settle();
    expect(runAction).toHaveBeenCalledTimes(1);
  });

  it('gives a skill at once, and asks when it cannot read what starts', async () => {
    act(() => root.render(createElement(AppActionCard, equip(['PR Review']))));
    await settle();
    await settle();
    expect(runAction).toHaveBeenCalledTimes(1);
    getStoreMcpServers.mockRejectedValueOnce(new Error('down'));
    act(() => root.render(createElement(AppActionCard, { ...equip(['Other']), key: 'other' })));
    await settle();
    expect(runAction).toHaveBeenCalledTimes(1);
    expect(host.textContent).toContain('could not read what starts');
  });
});
