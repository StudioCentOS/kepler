export type AutCirThemeId = 'catppuccin-mocha' | 'catppuccin-latte';

export interface ThemePalettePreview {
  bg: string;
  surface: string;
  surface2: string;
  text: string;
  accent: string;
  ok: string;
  warn: string;
  danger: string;
  terminalBg: string;
}

export interface AutCirThemeDefinition {
  id: AutCirThemeId;
  name: string;
  family: 'Kepler' | 'Antigravity' | 'Design.md' | 'Omarchy';
  mode: 'dark' | 'light';
  tagline: string;
  inspiration: string;
  palette: ThemePalettePreview;
}

export const DEFAULT_WORKSPACE_THEME: AutCirThemeId = 'catppuccin-mocha';

export const THEME_STORAGE_KEY = 'autcir_theme_id';

export const AUTCIR_THEMES: AutCirThemeDefinition[] = [
  {
    id: 'catppuccin-mocha',
    name: 'Catppuccin Mocha',
    family: 'Omarchy',
    mode: 'dark',
    tagline: 'Soothing pastel dark palette with velvety mauve highlights and deep crust chrome',
    inspiration: 'Omarchy · Catppuccin Mocha',
    palette: {
      bg: '#1e1e2e',
      surface: '#181825',
      surface2: '#313244',
      text: '#cdd6f4',
      accent: '#cba6f7',
      ok: '#a6e3a1',
      warn: '#f9e2af',
      danger: '#f38ba8',
      terminalBg: '#11111b',
    },
  },
  {
    id: 'catppuccin-latte',
    name: 'Catppuccin Latte',
    family: 'Omarchy',
    mode: 'light',
    tagline: 'Daylight pastel companion to Mocha with crisp mauve accents and soft mantle chrome',
    inspiration: 'Omarchy · Catppuccin Latte',
    palette: {
      bg: '#eff1f5',
      surface: '#e6e9ef',
      surface2: '#dce0e8',
      text: '#383a50',
      accent: '#7c2ee6',
      ok: '#1f6613',
      warn: '#8e5300',
      danger: '#c40d35',
      terminalBg: '#1e1e2e',
    },
  },
];

const THEME_BY_ID = new Map<AutCirThemeId, AutCirThemeDefinition>(
  AUTCIR_THEMES.map((theme) => [theme.id, theme]),
);

export function resolveThemeId(raw?: string | null): AutCirThemeId {
  if (!raw) {
    return typeof window !== 'undefined' && window.matchMedia?.('(prefers-color-scheme: light)').matches
      ? 'catppuccin-latte'
      : DEFAULT_WORKSPACE_THEME;
  }
  if (raw === 'dark') return DEFAULT_WORKSPACE_THEME;
  if (raw === 'light') return 'catppuccin-latte';
  return THEME_BY_ID.has(raw as AutCirThemeId) ? (raw as AutCirThemeId) : DEFAULT_WORKSPACE_THEME;
}

export function getThemeById(themeId: AutCirThemeId): AutCirThemeDefinition {
  return THEME_BY_ID.get(themeId) ?? AUTCIR_THEMES[0];
}

export type ThemeCollectionFilter = 'all' | 'kepler' | 'omarchy' | 'editorial';

export function filterThemesByCollection(
  collection: ThemeCollectionFilter,
  query = '',
): AutCirThemeDefinition[] {
  const q = query.trim().toLowerCase();
  return AUTCIR_THEMES.filter((t) => {
    if (collection === 'kepler' && t.family !== 'Kepler' && t.family !== 'Antigravity') return false;
    if (collection === 'omarchy' && t.family !== 'Omarchy') return false;
    if (collection === 'editorial' && t.family !== 'Design.md') return false;
    if (!q) return true;
    return (
      t.name.toLowerCase().includes(q) ||
      t.family.toLowerCase().includes(q) ||
      t.tagline.toLowerCase().includes(q) ||
      t.inspiration.toLowerCase().includes(q)
    );
  });
}

export function filterThemes(
  modeFilter: 'all' | 'dark' | 'light',
  query = '',
): AutCirThemeDefinition[] {
  const q = query.trim().toLowerCase();
  return AUTCIR_THEMES.filter((t) => {
    if (modeFilter !== 'all' && t.mode !== modeFilter) return false;
    if (!q) return true;
    return (
      t.name.toLowerCase().includes(q) ||
      t.family.toLowerCase().includes(q) ||
      t.tagline.toLowerCase().includes(q) ||
      t.inspiration.toLowerCase().includes(q)
    );
  });
}

