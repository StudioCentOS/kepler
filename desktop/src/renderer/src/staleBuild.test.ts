// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from 'vitest';
import { reloadOnStaleBuild } from './staleBuild';

beforeEach(() => sessionStorage.clear());

it('reloads once when a view of the old build is gone, and not again right after', () => {
  const target = new EventTarget();
  const reload = vi.fn();
  let now = 1_000_000;
  reloadOnStaleBuild(target, sessionStorage, reload, () => now);
  target.dispatchEvent(new Event('vite:preloadError'));
  target.dispatchEvent(new Event('vite:preloadError'));
  expect(reload).toHaveBeenCalledTimes(1);
  now += 60_000;
  target.dispatchEvent(new Event('vite:preloadError'));
  expect(reload).toHaveBeenCalledTimes(2);
});
