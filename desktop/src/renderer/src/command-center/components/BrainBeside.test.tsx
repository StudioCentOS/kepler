// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { api } from '../apiClient';
import { BrainBeside } from './BrainBeside';

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('asks only a search that rests, and says who does not answer', async () => {
  const ask = vi.spyOn(api, 'askBrainBeside').mockResolvedValue({ name: 'Acme', problem: 'late', found: [] });
  const page = document.createElement('div');
  const root = createRoot(page);
  const search = async (query: string): Promise<void> => {
    act(() => root.render(createElement(BrainBeside, { query })));
    await act(async () => { await vi.advanceTimersByTimeAsync(600); });
  };
  for (const query of ['', ' in ', '#tag', '#']) await search(query);
  expect(ask).not.toHaveBeenCalled();
  await search('invoice');
  expect(ask.mock.calls).toEqual([['invoice']]);
  expect(page.textContent).toContain('Acme does not answer now.');
  ask.mockResolvedValue({ name: 'Acme', problem: null, found: [{ title: 'One', text: '<b>x</b>', when: null }] });
  await search('invoices');
  expect(page.textContent).toContain('<b>x</b>');
  act(() => root.unmount());
});
