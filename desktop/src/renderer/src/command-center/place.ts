import { useEffect } from 'react';

/** The pages that have an address: a link, a bookmark or a reload opens the same one. */
const PLACES = {
  '#inbox': 'inbox',
  '#brain': 'brain',
  '#cloud': 'cloud',
  '#browser': 'browser',
  '#automations': 'automations',
  '#board': 'board',
  '#market': 'plugins',
  '#settings': 'settings',
} as const;

export type Place = (typeof PLACES)[keyof typeof PLACES];

/** `null` when the address names no page: the chat, or a word of someone else. */
export function placeOf(hash: string): Place | null {
  return Object.hasOwn(PLACES, hash) ? PLACES[hash as keyof typeof PLACES] : null;
}

export function placeAddress(place: Place): string {
  return Object.entries(PLACES).find(([, name]) => name === place)![0];
}

/** The address of what is on screen. The chat is the plain address. */
export function hashOf(view: string, inboxOpen: boolean): string {
  const place = view === 'automations' && inboxOpen ? 'inbox' : view;
  return Object.entries(PLACES).find(([, name]) => name === place)?.[0] ?? '';
}

/** A page makes its own step back (`steps.ts`), so the address follows it without a second one. */
export function showAddress(hash: string): void {
  const { pathname, search } = window.location;
  if (window.location.hash !== hash) window.history.replaceState(window.history.state, '', pathname + search + hash);
}

/** Goes where the address says when a person writes it or follows a link to another page. */
export function useAddress(go: (place: Place) => void): void {
  useEffect(() => {
    const follow = (): void => {
      const place = placeOf(window.location.hash);
      if (place) go(place);
    };
    window.addEventListener('hashchange', follow);
    return () => window.removeEventListener('hashchange', follow);
  }, [go]);
}
