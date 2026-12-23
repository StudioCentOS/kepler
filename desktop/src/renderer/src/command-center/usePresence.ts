// Who else is on a whiteboard and where they point. One short call says both, so there is no socket.
import { useEffect, useRef, useState } from 'react';
import { api, type BoardPeer } from './apiClient';
import { useTabState } from './tabMemory';

const TOGETHER_MS = 900;
const ALONE_MS = 3000;
const isId = (value: unknown): value is string => typeof value === 'string' && value !== '';

export function usePresence(projectId: string, page: string, name: string, onVersion: (version: number) => void) {
  // The same id after a reload: a new one would show you to yourself until the old one falls silent.
  const [id] = useTabState('presence', Math.random().toString(36).slice(2, 10), isId);
  const [peers, setPeers] = useState<BoardPeer[]>([]);
  /** The pointer in drawing coordinates, null outside it. */
  const pointer = useRef<{ x: number; y: number } | null>(null);
  const shown = useRef(page);
  const tell = useRef(onVersion);
  shown.current = page;
  tell.current = onVersion;

  useEffect(() => {
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    const beat = async (): Promise<void> => {
      let others = 0;
      if (!document.hidden) {
        try {
          const seen = await api.boardPresence(projectId, { id, name, page: shown.current, x: pointer.current?.x ?? null, y: pointer.current?.y ?? null });
          if (!alive) return;
          others = seen.peers.length;
          setPeers(seen.peers);
          tell.current(seen.version);
        } catch {
          setPeers([]); // the drawing itself reports when the server is gone
        }
      }
      if (alive) timer = setTimeout(() => void beat(), others ? TOGETHER_MS : ALONE_MS);
    };
    void beat();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [projectId, id, name]);

  return { peers, pointer };
}
