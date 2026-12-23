// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const fetchMock = vi.fn();

function answer(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
}

beforeEach(() => {
  vi.resetModules();
  fetchMock.mockReset();
  window.history.replaceState(null, '', '/app/');
  vi.stubGlobal('fetch', fetchMock);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('browser session after a reload', () => {
  it('asks the server for the session behind the cookie and keeps its token in memory', async () => {
    fetchMock.mockImplementation(async (url: string, init: RequestInit) => {
      if (url === '/api/v1/auth/session') {
        expect(init.method).toBe('POST');
        expect(init.credentials).toBe('same-origin');
        expect(new Headers(init.headers).get('X-Kepler-Client')).toBe('1');
        return answer(200, { token: 'restored-token', user: { id: 'u1', email: 'a@example.test', role: 'owner' } });
      }
      if (url === '/api/v1/auth/status') return answer(200, { claimed: true });
      return answer(404, { error: 'unexpected' });
    });
    const { loadInitialWorkspaceSession, getSessionToken } = await import('./apiClient');
    const result = await loadInitialWorkspaceSession(false);
    expect(result.user?.id).toBe('u1');
    expect(getSessionToken()).toBe('restored-token');
  });

  it('shows the login screen when there is no session cookie', async () => {
    fetchMock.mockImplementation(async (url: string) => {
      if (url === '/api/v1/auth/session') return answer(401, { error: 'Missing bearer token' });
      if (url === '/api/v1/auth/status') return answer(200, { claimed: true });
      return answer(404, { error: 'unexpected' });
    });
    const { loadInitialWorkspaceSession, getSessionToken } = await import('./apiClient');
    const result = await loadInitialWorkspaceSession(false);
    expect(result.user).toBeNull();
    expect(getSessionToken()).toBeNull();
  });
});
