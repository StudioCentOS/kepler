// @vitest-environment jsdom
// The sign-in page asked for /auth/google/config on every load. When Google is not configured the
// server answers 404, which the console shows as an error and Lighthouse's errors-in-console fails.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AuthScreen } from './AuthScreen';
import { api } from './apiClient';
import { googleConfigAdvertised } from './googleSignIn';
import type { AuthStatus } from '../../../shared/commandCenter';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.restoreAllMocks();
});

function mount(status: Partial<AuthStatus>): void {
  act(() => {
    root.render(
      createElement(AuthScreen, {
        authStatus: { claimed: true, erosConfigured: false, ...status },
        inviteToken: '',
        onAuthenticated: () => undefined,
      }),
    );
  });
}

describe('googleConfigAdvertised', () => {
  it('is true only when the server marks the Google provider as configured', () => {
    expect(googleConfigAdvertised(undefined)).toBe(false);
    expect(googleConfigAdvertised([{ id: 'github', label: 'GitHub', configured: true }] as never)).toBe(false);
    expect(googleConfigAdvertised([{ id: 'google', label: 'Google', configured: false }] as never)).toBe(false);
    expect(googleConfigAdvertised([{ id: 'google', label: 'Google', configured: true }] as never)).toBe(true);
  });
});

describe('sign-in page requests', () => {
  it('does not ask for the Google config when Google is not configured', () => {
    const spy = vi.spyOn(api, 'getGoogleConfig').mockRejectedValue(new Error('404'));
    mount({ oidcProviders: [{ id: 'google', label: 'Google', configured: false }] });
    expect(spy).not.toHaveBeenCalled();
  });

  it('asks for it when Google is configured', () => {
    const spy = vi.spyOn(api, 'getGoogleConfig').mockResolvedValue({ enabled: false });
    mount({ oidcProviders: [{ id: 'google', label: 'Google', configured: true }] });
    expect(spy).toHaveBeenCalledTimes(1);
  });
});
