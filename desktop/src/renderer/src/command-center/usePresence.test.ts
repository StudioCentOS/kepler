// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it, vi } from 'vitest';
import { api } from './apiClient';
import { usePresence } from './usePresence';

afterEach(() => vi.restoreAllMocks());

it('says who is drawing, and is the same window after a reload', async () => {
  const beat = vi.spyOn(api, 'boardPresence').mockResolvedValue({ peers: [], version: 1 });
  const Probe = (): null => {
    usePresence('p1', 'p0', 'Ada', () => undefined);
    return null;
  };
  for (let load = 0; load < 2; load += 1) {
    const root = createRoot(document.createElement('div'));
    await act(async () => root.render(createElement(Probe)));
    await act(async () => root.unmount());
  }
  const [first, second] = beat.mock.calls.map(([, peer]) => peer);
  expect(first).toMatchObject({ name: 'Ada', page: 'p0' });
  expect(second?.id).toBe(first?.id);
});
