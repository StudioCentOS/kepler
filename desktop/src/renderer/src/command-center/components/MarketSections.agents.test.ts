// @vitest-environment jsdom
// The 12 built-in specialists are recreated by the server, so the Market offers Turn off instead of an Uninstall that does nothing.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

const setEnabled = vi.fn(async () => true);
const remove = vi.fn(async () => true);

vi.mock('../useAgentStore', async () => {
  const actual = await vi.importActual<typeof import('../useAgentStore')>('../useAgentStore');
  return {
    ...actual,
    useAgentStore: () => ({
      rows: [
        { key: 'b', name: 'Backend Engineering', description: 'Owns the server', agent: { id: 'a1', slug: 'v02-backend', name: 'Backend Engineering', enabled: true } },
        { key: 'f', name: 'Frontend Engineering', description: 'Owns the UI', agent: { id: 'a2', slug: 'v03-frontend', name: 'Frontend Engineering', enabled: false } },
        { key: 'm', name: 'My Reviewer', description: 'Mine', agent: { id: 'a3', slug: 'my-reviewer', name: 'My Reviewer', enabled: true } },
      ],
      busy: '',
      instructions: async () => '',
      install: async () => true,
      create: async () => true,
      setEnabled,
      remove,
    }),
  };
});

import { MarketSections } from './MarketSections';
import { isBuiltInSpecialist } from '../useAgentStore';

let host: HTMLDivElement;
let root: Root;

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement): void {
    this.open = true;
  };
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  setEnabled.mockClear();
  remove.mockClear();
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
  act(() =>
    root.render(
      createElement(MarketSections, {
        scope: 'installed',
        query: '',
        cards: [],
        renderCard: () => null,
        loading: false,
        skills: [],
        mcpServers: [],
        onRefreshStore: async () => undefined,
        onAddPlugin: () => undefined,
        onToast: () => undefined,
        canGovern: true,
        onManageRules: () => undefined,
        onManageMcp: () => undefined,
      } as unknown as Parameters<typeof MarketSections>[0]),
    ),
  );
  act(() => [...host.querySelectorAll('button')].find((b) => b.textContent?.startsWith('Agents'))?.click());
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const openMenu = (name: string): void =>
  act(() => (host.querySelector(`button[aria-label="Actions for ${name}"]`) as HTMLButtonElement).click());
const item = (label: string): HTMLButtonElement | undefined =>
  [...host.querySelectorAll<HTMLButtonElement>('[role=menuitem]')].find((b) => b.textContent === label);

describe('Market agents', () => {
  it('recognises the seeded specialists by their slug', () => {
    expect(isBuiltInSpecialist({ slug: 'v02-backend' })).toBe(true);
    expect(isBuiltInSpecialist({ slug: 'my-reviewer' })).toBe(false);
    expect(isBuiltInSpecialist(undefined)).toBe(false);
  });

  it('turns a built-in specialist off instead of uninstalling it', () => {
    openMenu('Backend Engineering');
    expect(item('Uninstall')).toBeUndefined();
    act(() => item('Turn off')?.click());
    expect(setEnabled).toHaveBeenCalledWith(expect.objectContaining({ id: 'a1' }), false);
    expect(remove).not.toHaveBeenCalled();
  });

  it('says a specialist is turned off and offers to turn it on', () => {
    expect(host.textContent).toContain('Turned off. Owns the UI');
    openMenu('Frontend Engineering');
    act(() => item('Turn on')?.click());
    expect(setEnabled).toHaveBeenCalledWith(expect.objectContaining({ id: 'a2' }), true);
  });

  it('uninstalls an agent the user made only after saying what is lost', () => {
    openMenu('My Reviewer');
    expect(item('Turn off')).toBeUndefined();
    act(() => item('Uninstall')?.click());
    expect(remove).not.toHaveBeenCalled();
    const question = host.querySelector('dialog.kp-install')!;
    expect(question.textContent).toContain('Uninstall My Reviewer?');
    expect(question.textContent).toContain('there is no other copy');
    act(() => [...question.querySelectorAll('button')].find((b) => b.textContent === 'Uninstall')?.click());
    expect(remove).toHaveBeenCalledTimes(1);
  });
});
