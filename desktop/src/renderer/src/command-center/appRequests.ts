import { useEffect } from 'react';
import { placeAddress, type Place } from './place';
import type { AutCirThemeId } from './themes';

// What the Orchestrator asks of the window itself: another page, the other theme.
const THEME = 'kepler:theme';
let marketSearch = '';

export function requestTheme(theme: 'dark' | 'light'): void {
  const id: AutCirThemeId = theme === 'dark' ? 'catppuccin-mocha' : 'catppuccin-latte';
  window.dispatchEvent(new CustomEvent(THEME, { detail: id }));
}

export function useThemeRequests(choose: (id: AutCirThemeId) => void): void {
  useEffect(() => {
    const listen = (event: Event): void => choose((event as CustomEvent<AutCirThemeId>).detail);
    window.addEventListener(THEME, listen);
    return () => window.removeEventListener(THEME, listen);
  }, [choose]);
}

/** Opens a page. The words are for the Market, which opens with them already searched. */
export function requestPage(place: Place, search = ''): void {
  marketSearch = place === 'plugins' ? search : '';
  window.location.hash = placeAddress(place);
}

/** The words to search when the Market opens, given once. */
export function takeMarketSearch(): string {
  const words = marketSearch;
  marketSearch = '';
  return words;
}
