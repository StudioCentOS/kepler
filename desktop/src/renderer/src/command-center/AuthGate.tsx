import { useState, type ReactElement } from 'react';
import { Palette } from 'lucide-react';
import type { AuthStatus, UserPublic } from '../../../shared/commandCenter';
import { KeplerLockup } from './KeplerBrand';
import { AUTCIR_THEMES, getThemeById, type AutCirThemeId } from './themes';
import { AuthScreen } from './AuthScreen';

interface AuthGateProps {
  status: AuthStatus;
  theme: AutCirThemeId;
  onSelectTheme: (themeId: AutCirThemeId) => void;
  onAuthenticated: (user: UserPublic) => void;
}

export function AuthGate({ status, theme, onSelectTheme, onAuthenticated }: AuthGateProps): ReactElement {
  const themeMode = getThemeById(theme).mode;
  const [inviteToken] = useState(() => new URLSearchParams(window.location.search).get('invite') ?? '');

  return (
    <main className="cc-auth-page" data-cc-theme={theme} data-cc-mode={themeMode}>
      <div className="cc-auth-card">
        <div className="cc-auth-brand">
          <div style={{ display: 'flex', alignItems: 'center', gap: 12, minWidth: 0 }}>
            <KeplerLockup width={176} />
            <span className="cc-auth-family">by er0s</span>
          </div>
          <label className="cc-auth-theme-wrap" title="Select workspace theme">
            <Palette size={14} aria-hidden="true" />
            <select
              aria-label="Workspace theme"
              className="cc-select cc-auth-theme-select"
              value={theme}
              onChange={(event) => onSelectTheme(event.target.value as AutCirThemeId)}
            >
              {AUTCIR_THEMES.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </select>
          </label>
        </div>

        <AuthScreen authStatus={status} inviteToken={inviteToken} onAuthenticated={onAuthenticated} />

      </div>
    </main>
  );
}