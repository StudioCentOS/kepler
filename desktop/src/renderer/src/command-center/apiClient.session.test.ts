import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { getSessionToken, loadInitialWorkspaceSession, setSessionToken } from './apiClient';

interface Call { path: string; method: string; authorization?: string | null }

let calls: Call[] = [];
let responses: Record<string, { status: number; text: string }> = {};

beforeEach(() => {
  calls = [];
  responses = {};
  (globalThis as unknown as { window: unknown }).window = {
    kepler: {
      requestCommandCenter: vi.fn(async (request: Call) => {
        calls.push(request);
        return responses[request.path] ?? { status: 404, text: '{"error":"not found"}' };
      }),
    },
  };
});

afterEach(() => {
  delete (globalThis as unknown as { window?: unknown }).window;
});

describe('desktop initial session', () => {
  it('falls through to the login screen when a remote control plane has no sidecar session route', async () => {
    responses['/auth/status'] = {
      status: 200,
      text: JSON.stringify({ claimed: true, oidcProviders: [], signupOpen: false }),
    };
    const result = await loadInitialWorkspaceSession(true);
    expect(calls.map((call) => call.path)).toEqual(['/desktop/session', '/auth/status']);
    expect(result.user).toBeNull();
    expect(result.authStatus.claimed).toBe(true);
  });

  it('keeps the sidecar session when the desktop control plane is loopback', async () => {
    responses['/desktop/session'] = {
      status: 200,
      text: JSON.stringify({
        token: 'session-token',
        user: { id: 'u1', email: 'owner@local.test', role: 'owner', organizationId: 'o1' },
      }),
    };
    responses['/auth/status'] = { status: 200, text: JSON.stringify({ claimed: true, organizationName: 'Local org' }) };
    const result = await loadInitialWorkspaceSession(true);
    expect(result.user?.id).toBe('u1');
    expect(calls.map((call) => call.path)).toEqual(['/desktop/session', '/auth/status']);
  });

  describe('the session saved by the desktop app', () => {
    const SAVED = 'savedSessionToken0123456789abcdef';
    const status = { status: 200, text: JSON.stringify({ claimed: true, organizationName: 'Remote org' }) };
    let vault: { load: ReturnType<typeof vi.fn>; save: ReturnType<typeof vi.fn>; clear: ReturnType<typeof vi.fn> };

    beforeEach(() => {
      setSessionToken(null);
      vault = {
        load: vi.fn(async () => SAVED),
        save: vi.fn(async () => true),
        clear: vi.fn(async () => undefined),
      };
      (window as unknown as { kepler: Record<string, unknown> }).kepler.sessionVault = vault;
      vault.clear.mockClear();
      responses['/auth/status'] = status;
    });

    it('signs the person back in at launch with the saved token', async () => {
      responses['/auth/session'] = {
        status: 200,
        text: JSON.stringify({ token: SAVED, user: { id: 'u1', email: 'a@b.test', role: 'owner', organizationId: 'o1' } }),
      };
      const result = await loadInitialWorkspaceSession(true);
      expect(result.user?.id).toBe('u1');
      expect(getSessionToken()).toBe(SAVED);
      const restore = calls.find((call) => call.path === '/auth/session');
      expect(restore?.authorization).toBe(`Bearer ${SAVED}`);
      expect(vault.clear).not.toHaveBeenCalled();
    });

    it('throws the saved token away when the server says the session is over', async () => {
      responses['/auth/session'] = { status: 401, text: '{"error":"Invalid session"}' };
      const result = await loadInitialWorkspaceSession(true);
      expect(result.user).toBeNull();
      expect(getSessionToken()).toBeNull();
      expect(vault.clear).toHaveBeenCalledTimes(1);
    });

    it('keeps the saved token when the answer is a 403, which a proxy can send', async () => {
      responses['/auth/session'] = { status: 403, text: '' };
      const result = await loadInitialWorkspaceSession(true);
      expect(result.user).toBeNull();
      expect(vault.clear).not.toHaveBeenCalled();
    });

    it('does not keep the sidecar session of a local server, which is minted again at every launch', async () => {
      responses['/desktop/session'] = {
        status: 200,
        text: JSON.stringify({ token: 'sidecarToken0123456789abcdef', user: { id: 'u2', email: 'o@l.test', role: 'owner', organizationId: 'o1' } }),
      };
      const result = await loadInitialWorkspaceSession(true);
      expect(result.user?.id).toBe('u2');
      expect(vault.save).not.toHaveBeenCalled();
    });

    it('leaves the saved copy alone when the page drops its session after a 401 elsewhere', () => {
      setSessionToken(SAVED);
      vault.save.mockClear();
      setSessionToken(null, 'leave');
      expect(getSessionToken()).toBeNull();
      expect(vault.clear).not.toHaveBeenCalled();
      expect(vault.save).not.toHaveBeenCalled();
    });

    it('keeps the saved token when the server cannot be reached', async () => {
      responses['/auth/session'] = { status: 502, text: '' };
      await expect(loadInitialWorkspaceSession(true)).rejects.toThrow();
      expect(vault.clear).not.toHaveBeenCalled();
      expect(getSessionToken()).toBeNull();
    });

    it('asks nothing of the vault when there is no saved token', async () => {
      vault.load.mockResolvedValue(null);
      const result = await loadInitialWorkspaceSession(true);
      expect(result.user).toBeNull();
      expect(calls.some((call) => call.path === '/auth/session')).toBe(false);
    });

    it('saves a new sign-in and forgets it only on sign-out', () => {
      setSessionToken(SAVED);
      expect(vault.save).toHaveBeenCalledWith(SAVED);
      expect(vault.clear).not.toHaveBeenCalled();
      setSessionToken(null);
      expect(vault.clear).toHaveBeenCalledTimes(1);
    });
  });
});
