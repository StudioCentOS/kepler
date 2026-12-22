import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { AUTCIR_THEMES } from '../themes';
import { ThemeStudioView } from './ThemeStudioView';

const render = (activeThemeId: Parameters<typeof ThemeStudioView>[0]['activeThemeId']): string =>
  renderToStaticMarkup(createElement(ThemeStudioView, { activeThemeId, onSelectTheme: () => undefined }));

describe('the theme picker', () => {
  it('shows each theme once, by name and tone, with no token names or contrast figures', () => {
    const html = render('catppuccin-mocha');
    for (const theme of AUTCIR_THEMES) expect(html.split(`>${theme.name}<`).length - 1).toBe(1);
    expect(html).not.toContain('--cc-');
    expect(html).not.toMatch(/\d+\.\d:1/);
    expect(html).not.toContain('Apply');
    expect(html).not.toMatch(/>[^<]*Omarchy/);
  });

  it('marks only the active theme', () => {
    const html = render('catppuccin-latte');
    const pressed = html.match(/<button[^>]*class="kp-theme"[^>]*aria-pressed="true"[^>]*>.*?<\/button>/g) ?? [];
    expect(pressed).toHaveLength(1);
    expect(pressed[0]).toContain('Catppuccin Latte');
    expect(html.match(/class="kp-theme" aria-pressed="false"/g)).toHaveLength(AUTCIR_THEMES.length - 1);
  });
});
