import { useCallback, useEffect, useRef, useState } from 'react';

/** What the browser keeps for one step: the page that was shown, and how far from the first it is. */
interface Step<Page> {
  page: Page;
  at: number;
}

function stepOf<Page>(state: unknown): Step<Page> | null {
  const step = (state as { kepler?: Step<Page> } | null)?.kepler;
  return step && typeof step.at === 'number' ? step : null;
}

const same = (a: object, b: object): boolean => JSON.stringify(a) === JSON.stringify(b);

/**
 * The pages a person went through, kept in the browser's own history: the arrows of Kepler, the back
 * button of the browser and the one of a phone all walk the same steps, and none of them leaves Kepler
 * while there is a page to go back to.
 */
export function useSteps<Page extends object>(first: Page, show: (page: Page) => void) {
  const [at, setAt] = useState(() => stepOf<Page>(window.history.state)?.at ?? 0);
  const [last, setLast] = useState(at);
  const here = useRef(at);
  const latest = useRef({ first, show });
  latest.current.show = show;

  useEffect(() => {
    const keep = (step: Step<Page>): void => {
      window.history.replaceState({ ...window.history.state, kepler: step }, '');
    };
    // A reload keeps its place among the steps.
    keep({ page: latest.current.first, at: here.current });
    const follow = (event: PopStateEvent): void => {
      const step = stepOf<Page>(event.state);
      // An address written by hand has no step yet: the page it opens makes one.
      if (!step) return;
      here.current = step.at;
      setAt(step.at);
      setLast((known) => Math.max(known, step.at));
      latest.current.show(step.page);
    };
    window.addEventListener('popstate', follow);
    return () => window.removeEventListener('popstate', follow);
  }, []);

  /** One step forward, unless the page is the one on screen. */
  const step = useCallback((from: Page, to: Page): void => {
    const state = window.history.state as object | null;
    const written = !stepOf<Page>(state);
    if (same(from, to) && !written) return;
    here.current += 1;
    const next = { ...state, kepler: { page: to, at: here.current } };
    if (written) window.history.replaceState(next, '');
    else window.history.pushState(next, '');
    setAt(here.current);
    setLast(here.current);
  }, []);

  const goBack = useCallback(() => window.history.back(), []);
  const goForward = useCallback(() => window.history.forward(), []);
  return { step, goBack, goForward, canGoBack: at > 0, canGoForward: at < last };
}
