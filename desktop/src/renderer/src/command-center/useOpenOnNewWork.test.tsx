// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeAll, expect, it, vi } from 'vitest';
import { useOpenOnNewWork } from './useOpenOnNewWork';

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

it('opens only when work appears where there was none', () => {
  const open = vi.fn();
  const Probe = ({ active, ready }: { active: number; ready: boolean }): null => {
    useOpenOnNewWork(active, ready, open);
    return null;
  };
  const root = createRoot(document.createElement('div'));
  const show = (active: number, ready = true): void => act(() => root.render(createElement(Probe, { active, ready })));
  show(0, false);
  show(2); // already there at load
  expect(open).not.toHaveBeenCalled();
  show(0);
  show(1);
  expect(open).toHaveBeenCalledTimes(1);
  show(2); // more of the same: the owner may have closed the panel
  expect(open).toHaveBeenCalledTimes(1);
  act(() => root.unmount());
});
