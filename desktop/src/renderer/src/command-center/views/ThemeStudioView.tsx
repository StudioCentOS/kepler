import type { CSSProperties } from 'react';
import { Check } from 'lucide-react';
import { AUTCIR_THEMES, type AutCirThemeDefinition, type AutCirThemeId } from '../themes';
import { Surface } from '../components/Surface';

export interface ThemeStudioViewProps {
  activeThemeId: AutCirThemeId;
  onSelectTheme: (themeId: AutCirThemeId) => void;
}

/** The themes, all in view: there are two, so there is nothing to search. */
export function ThemeStudioView({ activeThemeId, onSelectTheme }: ThemeStudioViewProps) {
  return (
    <Surface title="Theme">
      <div className="kp-themes-grid">
        {AUTCIR_THEMES.map((theme) => (
          <ThemeCard key={theme.id} theme={theme} active={theme.id === activeThemeId} onSelect={() => onSelectTheme(theme.id)} />
        ))}
      </div>
    </Surface>
  );
}

function ThemeCard({ theme, active, onSelect }: { theme: AutCirThemeDefinition; active: boolean; onSelect: () => void }) {
  const { palette } = theme;
  // The miniature is drawn from the theme's own palette, so it shows the theme whichever one is active.
  const colors = {
    '--t-bg': palette.bg,
    '--t-surface': palette.surface,
    '--t-raised': palette.surface2,
    '--t-text': palette.text,
    '--t-accent': palette.accent,
    '--t-ok': palette.ok,
    '--t-warn': palette.warn,
    '--t-danger': palette.danger,
  } as CSSProperties;

  return (
    <button type="button" className="kp-theme" aria-pressed={active} title={theme.tagline} onClick={onSelect}>
      <span className="kp-theme-mini" style={colors} aria-hidden="true">
        <span className="kp-theme-mini-side" />
        <span className="kp-theme-mini-main">
          <span className="kp-theme-mini-line is-long" />
          <span className="kp-theme-mini-line" />
          <span className="kp-theme-mini-row">
            <span className="kp-theme-mini-pill" />
            <span className="kp-theme-mini-dot is-ok" />
            <span className="kp-theme-mini-dot is-warn" />
            <span className="kp-theme-mini-dot is-danger" />
          </span>
        </span>
      </span>
      <span className="kp-theme-foot">
        <span className="kp-theme-text">
          <span className="kp-theme-name">{theme.name}</span>
          <span className="kp-theme-mode">{theme.mode === 'light' ? 'Light' : 'Dark'}</span>
        </span>
        {active && <Check size={14} className="kp-theme-check" aria-label="Active" />}
      </span>
    </button>
  );
}
