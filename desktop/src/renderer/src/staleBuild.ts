const KEY = 'kepler:reloaded-for-build';
const AGAIN_AFTER_MS = 30_000;

/** An update replaces the files of a page that is still open, so the next view it loads is no longer there.
 * One reload brings the new page. A second failure right after is another problem, and the error screen says it. */
export function reloadOnStaleBuild(target: EventTarget, storage: Storage, reload: () => void, now: () => number = Date.now): void {
  target.addEventListener('vite:preloadError', () => {
    try {
      if (now() - Number(storage.getItem(KEY) ?? 0) < AGAIN_AFTER_MS) return;
      storage.setItem(KEY, String(now()));
    } catch {
      return; // Without a memory of the last reload it could go on forever.
    }
    reload();
  });
}
