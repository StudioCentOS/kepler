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
  family: 'Kepler' | 'Antigravity' | 'Design.md';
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
    name: 'er0s Night',
    family: 'Kepler',
    mode: 'dark',
    tagline: 'Blue night with cream text and amber for what matters',
    inspiration: 'The er0s desktop',
    palette: {
      bg: '#20213a',
      surface: '#1b1c31',
      surface2: '#303253',
      text: '#e4e8f8',
      accent: '#f2b566',
      ok: '#a3dba0',
      warn: '#f2d29b',
      danger: '#f08ca6',
      terminalBg: '#161728',
    },
  },
  {
    id: 'catppuccin-latte',
    name: 'er0s Day',
    family: 'Kepler',
    mode: 'light',
    tagline: 'Warm paper by day, the same amber',
    inspiration: 'The er0s desktop',
    palette: {
      bg: '#f5f0e8',
      surface: '#ece6dd',
      surface2: '#e2dbd2',
      text: '#2f2c47',
      accent: '#8f4e06',
      ok: '#2a6a2e',
      warn: '#8c5307',
      danger: '#a91f3f',
      terminalBg: '#161728',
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

export type ThemeCollectionFilter = 'all' | 'kepler' | 'editorial';

export function filterThemesByCollection(
  collection: ThemeCollectionFilter,
  query = '',
): AutCirThemeDefinition[] {
  const q = query.trim().toLowerCase();
  return AUTCIR_THEMES.filter((t) => {
    if (collection === 'kepler' && t.family !== 'Kepler' && t.family !== 'Antigravity') return false;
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

