// The sign-in screen's tabs were styled for one class name and rendered with another, so they looked like plain text.
import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { AuthScreen } from './AuthScreen';

describe('sign-in screen styles', () => {
  it('uses only auth classes that the stylesheet defines', () => {
    const css = readFileSync(new URL('./commandCenter.css', import.meta.url), 'utf8');
    const html = renderToStaticMarkup(
      createElement(AuthScreen, {
        authStatus: { claimed: true, signupOpen: true, erosConfigured: false },
        inviteToken: '',
        onAuthenticated: () => undefined,
      }),
    );
    const used = new Set([...html.matchAll(/\b((?:cc|kp)-auth-[a-z-]+)/g)].map((m) => m[1]));
    expect(used.has('cc-auth-tab')).toBe(true);
    // cc-auth-form is only a hook for the submit handler and needs no rules of its own.
    const missing = [...used].filter((name) => name !== 'cc-auth-form' && !css.includes(`.${name}`));
    expect(missing).toEqual([]);
  });
});
