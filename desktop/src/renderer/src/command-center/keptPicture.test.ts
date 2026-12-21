// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const fetchMock = vi.fn();

beforeEach(() => {
  vi.resetModules();
  fetchMock.mockReset();
  vi.stubGlobal('fetch', fetchMock);
  URL.createObjectURL = vi.fn(() => 'blob:picture-1');
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('a picture kept with an earlier message', () => {
  it('is fetched with the session and handed back as an address the page can show', async () => {
    fetchMock.mockResolvedValue(new Response(new Uint8Array([112, 110, 103]), { status: 200, headers: { 'content-type': 'image/png' } }));
    const { setSessionToken } = await import('./apiClient');
    const { fetchPictureUrl } = await import('./keptPicture');
    setSessionToken('token-1');
    const address = await fetchPictureUrl('/api/v1/brain/stream/turns/t1/attachments/a1');
    expect(address).toBe('blob:picture-1');
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe('/api/v1/brain/stream/turns/t1/attachments/a1');
    expect(init.credentials).toBe('same-origin');
    expect(new Headers(init.headers).get('Authorization')).toBe('Bearer token-1');
  });

  it('gives nothing when the server refuses, and never fetches an address outside the API', async () => {
    fetchMock.mockResolvedValue(new Response('no', { status: 404 }));
    const { fetchPictureUrl } = await import('./keptPicture');
    expect(await fetchPictureUrl('/api/v1/brain/stream/turns/t1/attachments/a1')).toBeNull();
    fetchMock.mockClear();
    expect(await fetchPictureUrl('https://elsewhere.example/p.png')).toBeNull();
    expect(await fetchPictureUrl('//elsewhere.example/p.png')).toBeNull();
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
