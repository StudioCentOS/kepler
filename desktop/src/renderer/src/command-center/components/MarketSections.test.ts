// @vitest-environment jsdom
// The Market opens with the first cards of every group in view; the rest of a long group is one press away.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('../useAgentStore', () => ({
  isBuiltInSpecialist: () => false,
  useAgentStore: () => ({
    rows: [{ key: 'a1', name: 'Backend Engineering', description: 'Owns the server', agent: { id: 'a1' } }],
    instructions: async () => '',
    add: async () => undefined,
    remove: async () => undefined,
  }),
}));

import { MarketSections } from './MarketSections';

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

const cards = [{ key: 'p1', kind: 'installed_plugin' as const }];

const render = (query = '', shown = cards): void => {
  act(() =>
    root.render(
      createElement(MarketSections, {
        scope: 'installed',
        query,
        cards: shown,
        renderCard: (card: { key: string }) => createElement('div', { key: card.key, 'data-card': card.key }, 'Plugin card'),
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
};

describe('Market sections', () => {
  it('keeps what does nothing apart from what works', () => {
    render('', [...cards, { key: 'idea', kind: 'installed_plugin' as const, notConnected: 'Missing: a server.' }] as typeof cards);
    const inGroup = (title: string): string[] =>
      [...host.querySelectorAll(`section[aria-label="${title}"] [data-card]`)].map((card) => card.getAttribute('data-card') ?? '');
    expect(inGroup('Plugins')).toEqual(['p1']);
    expect(inGroup('Not connected yet')).toEqual(['idea']);
  });

  it('shows the first cards of a group, and all of them on demand', () => {
    const many = Array.from({ length: 6 }, (_, i) => ({ key: `p${i}`, kind: 'installed_plugin' as const }));
    render('', many);
    // Three show, and a fourth only where two stand side by side: the sheet decides by the width.
    expect(host.querySelectorAll('.is-short [data-card]')).toHaveLength(4);
    const all = [...host.querySelectorAll('button')].find((b) => b.textContent === 'Show all 6');
    act(() => all?.click());
    expect(host.querySelectorAll('[data-card]')).toHaveLength(6);
    expect(host.querySelector('.is-short')).toBeNull();
    expect(host.textContent).toContain('Plugins');
    expect(host.textContent).toContain('Agents');
  });

  it('opens a group on click and opens every group while searching', () => {
    render();
    const header = [...host.querySelectorAll('button')].find((b) => b.textContent?.startsWith('Plugins'));
    act(() => header?.click());
    expect(host.querySelector('[data-card]')).not.toBeNull();
    act(() => root.unmount());
    root = createRoot(host);
    render('plugin');
    expect(host.querySelector('[data-card]')).not.toBeNull();
  });
});

it('does not say that nothing matches while the registries are still being read', () => {
  const show = (loading: boolean): string => {
    act(() =>
      root.render(
        createElement(MarketSections, {
          scope: 'marketplace', query: 'mobbin', cards: [], renderCard: () => null, loading, skills: [], mcpServers: [],
          onRefreshStore: async () => undefined, onAddPlugin: () => undefined, onToast: () => undefined, canGovern: true,
          onManageRules: () => undefined, onManageMcp: () => undefined,
        } as unknown as Parameters<typeof MarketSections>[0]),
      ),
    );
    return host.querySelector('.kp-market-none')?.textContent ?? '';
  };
  expect(show(true)).toBe('Reading the registries…');
  expect(host.querySelector('[aria-label="Plugins"]')?.textContent).not.toContain('0');
  expect(show(false)).toBe('Nothing matches.');
  expect(host.querySelector('[aria-label="Plugins"]')?.textContent).toContain('0');
});
