import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { AuthScreen } from './AuthScreen';
import type { AuthStatus } from '../../../shared/commandCenter';

function renderAuth(status: Partial<AuthStatus> = {}): string {
  return renderToStaticMarkup(
    createElement(AuthScreen, {
      authStatus: { claimed: true, erosConfigured: false, ...status },
      inviteToken: '',
      onAuthenticated: () => undefined,
    }),
  );
}

describe('AuthScreen enterprise SSO', () => {
  it('lists every configured provider as a sign-in choice and hides unconfigured providers', () => {
    const html = renderAuth({
      oidcProviders: [
        { id: 'github', label: 'GitHub Enterprise', configured: true },
        { id: 'google', label: 'Google Workspace', configured: true },
        { id: 'okta', label: 'Okta', configured: true },
      ],
    });
    expect(html).toContain('aria-label="Sign in with GitHub Enterprise"');
    expect(html).toContain('aria-label="Sign in with Google Workspace"');
    expect(html).toContain('aria-label="Sign in with Okta"');
    expect(html).toContain('Or continue with');
    expect(html).toContain('Continue with Google');
  });

  it('does not offer enterprise SSO when no provider is configured', () => {
    const html = renderAuth({
      oidcProviders: [{ id: 'okta', label: 'Okta', configured: false }],
    });
    expect(html).not.toContain('aria-label="Sign in with Okta"');
    expect(html).not.toContain('Or continue with');
    // Nothing is missing for the person who signs in, so nothing is said about it.
    expect(html).not.toContain('sign-in providers');
  });
});

describe('AuthScreen account creation on a server that already has an owner', () => {
  it('offers Create account only when the server says sign-up is open', () => {
    expect(renderAuth({ signupOpen: true })).toContain('Create account');
    expect(renderAuth({ signupOpen: false })).not.toContain('Create account');
    expect(renderAuth({})).not.toContain('Create account');
  });

  it('keeps the first-run Create workspace tab for an unclaimed server, without a second creation tab', () => {
    const html = renderAuth({ claimed: false, signupOpen: true });
    expect(html).toContain('Create workspace');
    expect(html).not.toContain('Create account');
  });
});
