import { useEffect, useRef } from 'react';

/** The pages that have an address: a link, a bookmark or a reload opens the same one. */
const PLACES = {
  '#inbox': 'inbox',
  '#agents': 'agents',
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

const PROJECT = '#project=';

/** The project that an address names by id, key or name: `#project=my%20app`. */
export function projectOf<P extends { id: string; key: string; name: string }>(hash: string, projects: P[]): P | null {
  if (!hash.startsWith(PROJECT)) return null;
  let wanted: string;
  try {
    wanted = decodeURIComponent(hash.slice(PROJECT.length)).trim().toLowerCase();
  } catch {
    return null;
  }
  return projects.find((p) => [p.id, p.key, p.name].some((word) => word.toLowerCase() === wanted)) ?? null;
}

/** The conversation that an address names: `#chat=stream-1a2b3c4d`. `kepler do` opens the app on it. */
export function chatOf(hash: string): string | null {
  return /^#chat=([\w-]{1,80})$/.exec(hash)?.[1] ?? null;
}

/** Opens the conversation of the address, now or when the address changes, and once. */
export function useChatAddress(open: (sessionId: string) => void): void {
  const latest = useRef(open);
  latest.current = open;
  useEffect(() => {
    const follow = (): void => {
      const sessionId = chatOf(window.location.hash);
      if (!sessionId) return;
      showAddress('');
      latest.current(sessionId);
    };
    follow();
    window.addEventListener('hashchange', follow);
    return () => window.removeEventListener('hashchange', follow);
  }, []);
}

/** Opens the project of the address, now or as soon as the projects are read, and once. */
export function useProjectAddress<P extends { id: string; key: string; name: string }>(projects: P[], open: (project: P) => void): void {
  useEffect(() => {
    const follow = (): void => {
      const project = projectOf(window.location.hash, projects);
      if (!project) return;
      showAddress('');
      open(project);
    };
    follow();
    window.addEventListener('hashchange', follow);
    return () => window.removeEventListener('hashchange', follow);
  }, [projects, open]);
}
