import { useEffect, useRef } from 'react';

/**
 * Opens the panel when work appears where there was none. Only the change counts: what is already
 * there at load, or a panel the owner just closed, is left alone.
 */
export function useOpenOnNewWork(active: number, ready: boolean, open: () => void): void {
  const before = useRef<number | null>(null);
  const openRef = useRef(open);
  openRef.current = open;
  useEffect(() => {
    if (!ready) return;
    const previous = before.current;
    before.current = active;
    if (previous === 0 && active > 0) openRef.current();
  }, [active, ready]);
}
