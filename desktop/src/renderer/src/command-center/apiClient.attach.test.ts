import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { api } from './apiClient';

const fetchMock = vi.fn();

beforeEach(() => {
  fetchMock.mockReset();
  fetchMock.mockImplementation(async () => new Response(JSON.stringify({ repository: { id: 'r' } }), { status: 201, headers: { 'content-type': 'application/json' } }));
  vi.stubGlobal('fetch', fetchMock);
  vi.stubGlobal('window', {});
});

afterEach(() => vi.unstubAllGlobals());

it('attaches in a browser the folder the person chose, never the one the server runs in', async () => {
  await api.chooseAndAttachLocalRepository('p1', async () => '/work/shop');
  const call = fetchMock.mock.calls.find(([url]) => String(url).includes('attach-local'));
  expect(JSON.parse(String(call?.[1]?.body))).toEqual({ projectId: 'p1', localPath: '/work/shop' });
});

it('attaches nothing when the person closes the choice', async () => {
  expect(await api.chooseAndAttachLocalRepository('p1', async () => null)).toBeNull();
  expect(fetchMock).not.toHaveBeenCalled();
});
