import { useMemo, useState } from 'react';
import type { CSSProperties } from 'react';
import { Check, Palette, Search } from 'lucide-react';
import { AUTCIR_THEMES, type AutCirThemeDefinition, type AutCirThemeId } from '../themes';
import { EmptyStateCard, FilterChipBar } from '../components/UiStates';

export interface ThemeStudioViewProps {
  activeThemeId: AutCirThemeId;
  onSelectTheme: (themeId: AutCirThemeId) => void;
}

type ThemeFilterId = 'all' | 'dark' | 'light';

/** The themes that match the tone filter and the words typed in the search box. */
export function visibleThemes(themes: readonly AutCirThemeDefinition[], filterId: ThemeFilterId, query: string): AutCirThemeDefinition[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  return themes.filter((theme) => {
    if (filterId !== 'all' && theme.mode !== filterId) return false;
    const haystack = `${theme.name} ${theme.inspiration} ${theme.mode}`.toLowerCase();
    return words.every((word) => haystack.includes(word));
  });
}

export function ThemeStudioView({ activeThemeId, onSelectTheme }: ThemeStudioViewProps) {
  const [filterId, setFilterId] = useState<ThemeFilterId>('all');
  const [query, setQuery] = useState('');

  const counts = useMemo(
    () => ({
      all: AUTCIR_THEMES.length,
      dark: AUTCIR_THEMES.filter((theme) => theme.mode === 'dark').length,
      light: AUTCIR_THEMES.filter((theme) => theme.mode === 'light').length,
    }),
    [],
  );
  const shown = useMemo(() => visibleThemes(AUTCIR_THEMES, filterId, query), [filterId, query]);

  return (
    <section className="kp-themes" aria-label="Workspace theme">
      <div className="kp-themes-bar">
        <label className="kp-themes-search">
          <Search size={14} aria-hidden="true" />
          <input
            aria-label="Search themes"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search themes"
          />
        </label>
        <FilterChipBar
          ariaLabel="Filter themes by tone"
          selectedId={filterId}
          onSelect={(id) => setFilterId(id as ThemeFilterId)}
          options={[
            { id: 'all', label: 'All', count: counts.all },
            { id: 'dark', label: 'Dark', count: counts.dark },
            { id: 'light', label: 'Light', count: counts.light },
          ]}
        />
      </div>

      {shown.length === 0 ? (
        <EmptyStateCard
          icon={<Palette size={20} />}
          title="No matching themes"
          description="Clear the search or show all themes."
          actionLabel="Show all themes"
          onAction={() => {
            setQuery('');
            setFilterId('all');
          }}
        />
      ) : (
        <div className="kp-themes-grid">
          {shown.map((theme) => (
            <ThemeCard key={theme.id} theme={theme} active={theme.id === activeThemeId} onSelect={() => onSelectTheme(theme.id)} />
          ))}
        </div>
      )}
    </section>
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
