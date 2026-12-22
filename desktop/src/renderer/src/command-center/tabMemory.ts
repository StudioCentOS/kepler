import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from 'react';

/** What a tab remembers across a reload. It is of this tab alone: two tabs can be in two places. */
const PREFIX = 'kepler:tab:';

function read(key: string): unknown {
  try { return JSON.parse(sessionStorage.getItem(PREFIX + key) ?? 'null'); }
  catch { return null; }
}

export function remember(key: string, value: unknown): void {
  try { sessionStorage.setItem(PREFIX + key, JSON.stringify(value)); }
  catch { /* A window that refuses storage starts from the beginning. */ }
}

/** Starts from the beginning at the next load. */
export function forgetTab(): void {
  try {
    for (const key of Object.keys(sessionStorage)) if (key.startsWith(PREFIX)) sessionStorage.removeItem(key);
  } catch { /* Nothing was kept. */ }
}

/** A state that is still there after a reload. `accepts` turns away what an older version left behind. */
export function useTabState<T>(key: string, initial: T, accepts: (value: unknown) => value is T): [T, Dispatch<SetStateAction<T>>] {
  const [value, setValue] = useState<T>(() => {
    const saved = read(key);
    return accepts(saved) ? saved : initial;
  });
  useEffect(() => remember(key, value), [key, value]);
  return [value, setValue];
}

/** Opens again, after a reload, the conversation that was open. A new chat stays a new chat. */
export function useReopenedConversation(userId: string, sessionId: string | null, open: (sessionId: string) => void): void {
  const key = `chat:${userId}`;
  const [saved] = useState(() => read(key));
  const last = useRef(sessionId);
  const latest = useRef(open);
  latest.current = open;
  useEffect(() => {
    if (typeof saved === 'string') latest.current(saved);
  }, [saved]);
  useEffect(() => {
    // The first value is only "not opened yet": it must not erase what is about to be opened.
    if (last.current === sessionId) return;
    last.current = sessionId;
    remember(key, sessionId);
  }, [key, sessionId]);
}
