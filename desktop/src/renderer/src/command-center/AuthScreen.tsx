import { createElement, Fragment, useEffect, useMemo, useState, type ChangeEvent, type FormEvent, type ReactNode } from 'react';
import { api, setSessionToken } from './apiClient';
import { handBackToDesktop, takeAuthError } from './desktopAuth';
import {
  googleConfigAdvertised,
  googleSignInAvailable,
  preloadGoogleSignIn,
  requestGoogleIdToken,
  type GoogleSignInConfig,
} from './googleSignIn';
import type { AuthStatus, OidcProviderPublic, UserPublic } from '../../../shared/commandCenter';

export type AuthScreenMode = 'owner' | 'invite' | 'login' | 'register';

const PROVIDER_FALLBACK: Record<OidcProviderPublic['id'], string> = {
  github: 'GitHub',
  google: 'Google',
  okta: 'Okta',
};

function providerLabel(provider: OidcProviderPublic): string {
  return provider.label?.trim() || provider.name?.trim() || PROVIDER_FALLBACK[provider.id] || provider.id;
}

function message(error: unknown): string {
  if (error instanceof Error && error.message) return error.message;
  return 'The request failed. Try again.';
}

function isBlank(value: string): boolean {
  return value.trim().length === 0;
}

interface AuthScreenProps {
  authStatus: AuthStatus;
  inviteToken: string;
  onAuthenticated: (user: UserPublic) => void;
}

export function AuthScreen({ authStatus, inviteToken, onAuthenticated }: AuthScreenProps): ReactNode {
  const [mode, setMode] = useState<AuthScreenMode>(() => (authStatus.claimed || inviteToken ? (inviteToken ? 'invite' : 'login') : 'owner'));
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [name, setName] = useState('');
  const [organization, setOrganization] = useState('');
  const [token, setToken] = useState(inviteToken);
  const [error, setError] = useState<string | null>(() => takeAuthError());
  const [busy, setBusy] = useState(false);
  const [googleConfig, setGoogleConfig] = useState<GoogleSignInConfig | null>(null);

  const googleAdvertised = googleConfigAdvertised(authStatus.oidcProviders);
  useEffect(() => {
    if (window.kepler?.browserSignIn || !googleAdvertised) return;
    let live = true;
    api
      .getGoogleConfig()
      .then((config) => {
        if (live && googleSignInAvailable(config)) setGoogleConfig(config);
      })
      .catch(() => {
        // Google is optional; the other sign-in methods still work.
      });
    return () => {
      live = false;
    };
  }, [googleAdvertised]);

  const providers = useMemo(() => {
    const configured = (authStatus.oidcProviders ?? []).filter((provider) => provider.configured);
    if (googleConfig && !configured.some((provider) => provider.id === 'google')) {
      configured.unshift({ id: 'google', label: 'Google', configured: true });
    }
    return configured;
  }, [authStatus.oidcProviders, googleConfig]);
  const canSubmit = useMemo(() => {
    if (busy) return false;
    if (mode === 'login' || mode === 'register') return !isBlank(email) && !isBlank(password);
    if (mode === 'owner') return !isBlank(email) && !isBlank(password) && !isBlank(name) && !isBlank(organization);
    return !isBlank(token) && !isBlank(name) && !isBlank(password);
  }, [busy, mode, email, password, name, organization, token]);

  const change = (setter: (value: string) => void) => (event: ChangeEvent<HTMLInputElement>) => setter(event.target.value);

  const formFields: ReactNode[] = [];
  /** The first field of the form takes the keyboard. */
  const field = (
    id: string,
    label: string,
    value: string,
    onChange: (value: string) => void,
    options: { type?: string; autoComplete?: string; placeholder?: string; minLength?: number } = {},
  ): ReactNode =>
    createElement(
      'label',
      { className: 'cc-field', key: id, htmlFor: id },
      createElement('span', { className: 'cc-label' }, label),
      createElement('input', {
        id,
        className: 'cc-input',
        type: options.type ?? 'text',
        value,
        required: true,
        minLength: options.minLength,
        autoComplete: options.autoComplete,
        placeholder: options.placeholder,
        autoFocus: formFields.length === 0,
        onChange: change(onChange),
      }),
    );

  const notice = (text: string): ReactNode =>
    createElement('p', { className: 'cc-auth-note', key: text }, text);

  async function submit(event: FormEvent): Promise<void> {
    event.preventDefault();
    if (!canSubmit) return;
    setBusy(true);
    setError(null);
    try {
      const result =
        mode === 'owner'
          ? await api.claimWorkspace({
              email: email.trim(),
              name: name.trim(),
              password,
              organizationName: organization.trim(),
            })
          : mode === 'invite'
            ? await api.acceptTeamInvite({ token: token.trim(), name: name.trim(), password })
            : mode === 'register'
              ? await api.registerAccount({ email: email.trim(), password })
              : await api.login({ email: email.trim(), password });
      setSessionToken(result.token);
      if (handBackToDesktop(result.token)) return;
      onAuthenticated(result.user);
    } catch (err) {
      setError(message(err));
      setBusy(false);
    }
  }

  async function startSso(provider: OidcProviderPublic): Promise<void> {
    setBusy(true);
    setError(null);
    try {
      if (window.kepler?.browserSignIn) {
        const result = await window.kepler.browserSignIn();
        setSessionToken(result.token);
        const me = await api.getMe();
        onAuthenticated(me.user);
        return;
      }
      if (provider.id === 'google') {
        let config = googleConfig;
        if (!googleSignInAvailable(config)) {
          config = await api.getGoogleConfig();
          if (googleSignInAvailable(config)) setGoogleConfig(config);
        }
        if (!googleSignInAvailable(config)) throw new Error('Google sign-in is not configured.');
        const idToken = await requestGoogleIdToken(config);
        const auth = await api.googleSignIn(idToken);
        setSessionToken(auth.token);
        if (handBackToDesktop(auth.token)) return;
        onAuthenticated(auth.user);
        return;
      }
      if (provider.id === 'github') {
        window.location.assign(api.oidcLoginUrl('github'));
        return;
      }
      const started = await api.startOidcLogin(provider.id);
      window.location.assign(started.authorizationUrl);
    } catch (err) {
      setError(message(err));
      setBusy(false);
    }
  }

  const title =
    mode === 'owner'
      ? 'Create your Kepler workspace'
      : mode === 'invite'
        ? 'Accept your team invitation'
        : mode === 'register'
          ? 'Create your Kepler account'
          : 'Sign in to Kepler';
  const subtitle =
    mode === 'owner'
      ? 'Claim this deployment, then invite teammates from the Team view.'
      : mode === 'invite'
        ? 'Enter the invitation token you were sent and choose your password.'
        : mode === 'register'
          ? 'This server is open to new accounts. Yours starts as the owner of its own workspace.'
          : authStatus.claimed && authStatus.organizationName
          ? `Welcome back to ${authStatus.organizationName}.`
          : 'Welcome back to Kepler.';

  const tabs: ReactNode[] = [];
  if (!authStatus.claimed) {
    tabs.push(
      createElement(
        'button',
        {
          key: 'owner',
          type: 'button',
          className: mode === 'owner' ? 'cc-auth-tab is-active' : 'cc-auth-tab',
          onClick: () => setMode('owner'),
        },
        'Create workspace',
      ),
    );
    tabs.push(
      createElement(
        'button',
        {
          key: 'login',
          type: 'button',
          className: mode === 'login' ? 'cc-auth-tab is-active' : 'cc-auth-tab',
          onClick: () => setMode('login'),
        },
        'Sign in',
      ),
    );
  } else if (inviteToken) {
    tabs.push(
      createElement(
        'button',
        {
          key: 'login',
          type: 'button',
          className: mode === 'login' ? 'cc-auth-tab is-active' : 'cc-auth-tab',
          onClick: () => setMode('login'),
        },
        'Sign in',
      ),
    );
    tabs.push(
      createElement(
        'button',
        {
          key: 'invite',
          type: 'button',
          className: mode === 'invite' ? 'cc-auth-tab is-active' : 'cc-auth-tab',
          onClick: () => setMode('invite'),
        },
        'Accept invite',
      ),
    );
  } else if (authStatus.signupOpen) {
    for (const [key, label] of [['login', 'Sign in'], ['register', 'Create account']] as const) {
      tabs.push(
        createElement(
          'button',
          {
            key,
            type: 'button',
            className: mode === key ? 'cc-auth-tab is-active' : 'cc-auth-tab',
            onClick: () => setMode(key),
          },
          label,
        ),
      );
    }
  }

  if (mode === 'owner') {
    formFields.push(field('owner-email', 'Work email', email, setEmail, { type: 'email', autoComplete: 'email' }));
    formFields.push(field('owner-name', 'Your name', name, setName, { autoComplete: 'name' }));
    formFields.push(field('owner-org', 'Organization', organization, setOrganization, { autoComplete: 'organization' }));
    formFields.push(field('owner-password', 'Password (minimum 10 characters)', password, setPassword, { type: 'password', autoComplete: 'new-password', minLength: 10 }));
  } else if (mode === 'invite') {
    formFields.push(field('invite-token', 'Invitation token', token, setToken, { autoComplete: 'off' }));
    formFields.push(field('invite-name', 'Your name', name, setName, { autoComplete: 'name' }));
    formFields.push(field('invite-password', 'Password (minimum 10 characters)', password, setPassword, { type: 'password', autoComplete: 'new-password', minLength: 10 }));
  } else if (mode === 'register') {
    formFields.push(field('register-email', 'Work email', email, setEmail, { type: 'email', autoComplete: 'email' }));
    formFields.push(field('register-password', 'Password (minimum 10 characters)', password, setPassword, { type: 'password', autoComplete: 'new-password' }));
  } else {
    formFields.push(field('login-email', 'Work email', email, setEmail, { type: 'email', autoComplete: 'email' }));
    formFields.push(field('login-password', 'Password', password, setPassword, { type: 'password', autoComplete: 'current-password' }));
  }

  return createElement(
    Fragment,
    null,
    createElement('h1', { className: 'cc-auth-title' }, title),
    createElement('p', { className: 'cc-auth-sub' }, subtitle),
    error
      ? createElement('div', { className: 'cc-alert error', role: 'alert', key: 'error' }, error)
      : null,
    tabs.length > 1 ? createElement('div', { className: 'cc-auth-tabs', key: 'tabs' }, ...tabs) : null,
    createElement(
      'form',
      { className: 'cc-auth-form', onSubmit: submit },
      ...formFields,
      createElement(
        'button',
        { className: 'cc-btn cc-btn-primary kp-touch-btn', type: 'submit', disabled: !canSubmit, style: { width: '100%' } },
        busy
          ? 'Working…'
          : mode === 'login'
            ? 'Sign In'
            : mode === 'register'
              ? 'Create Account & Sign In'
              : mode === 'invite'
                ? 'Redeem Invite & Join Workspace'
                : 'Initialize Workspace & Sign In',
      ),
    ),
    providers.length > 0
      ? createElement(
          'div',
          { className: 'cc-auth-sso', key: 'sso' },
          createElement('span', { className: 'cc-auth-sso-title' }, 'Or continue with'),
          ...providers.map((provider) =>
            createElement(
              'button',
              {
                key: provider.id,
                className: 'cc-btn kp-touch-btn',
                type: 'button',
                'aria-label': `Sign in with ${providerLabel(provider)}`,
                title: `Sign in with ${providerLabel(provider)}`,
                disabled: busy,
                onClick: () => void startSso(provider),
                onPointerDown: provider.id === 'google' ? preloadGoogleSignIn : undefined,
              },
              `Continue with ${providerLabel(provider)}`,
            ),
          ),
        )
      : notice(
          mode === 'owner'
            ? 'No external sign-in providers are configured, so this workspace starts with the owner password.'
            : 'No external sign-in providers are configured for this workspace.',
        ),
    mode === 'invite'
      ? createElement(
          'button',
          { className: 'cc-btn cc-btn-ghost kp-touch-btn', type: 'button', onClick: () => setMode('login') },
          'Back to Email Sign-In',
        )
      : null,
  );
}