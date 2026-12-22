// @vitest-environment jsdom
// The back button of the browser walks the pages of Kepler, like its own arrows.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, test } from 'vitest';
import { useSteps } from './steps';

interface Page {
  view: string;
}

let root: Root;
let page: Page;
let steps: ReturnType<typeof useSteps<Page>>;

function Probe(): null {
  steps = useSteps<Page>({ view: 'chat' }, (next) => {
    page = next;
  });
  return null;
}

const go = (view: string): void =>
  act(() => {
    steps.step(page, { view });
    page = { view };
  });

const walk = (move: () => void): Promise<void> =>
  act(async () => {
    const done = new Promise((resolve) => window.addEventListener('popstate', resolve, { once: true }));
    move();
    await done;
  });

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  window.history.replaceState(null, '');
  page = { view: 'chat' };
  root = createRoot(document.createElement('div'));
  act(() => root.render(createElement(Probe)));
});
afterEach(() => act(() => root.unmount()));

test('the browser goes back to the page before, and forward again', async () => {
  go('cloud');
  go('market');
  await walk(() => window.history.back());
  expect(page.view).toBe('cloud');
  await walk(() => steps.goBack());
  expect(page.view).toBe('chat');
  expect([steps.canGoBack, steps.canGoForward]).toEqual([false, true]);
  await walk(() => steps.goForward());
  expect(page.view).toBe('cloud');
});

test('opening the page already on screen is not a step', () => {
  const before = window.history.length;
  go('chat');
  expect(window.history.length).toBe(before);
  expect(steps.canGoBack).toBe(false);
});
