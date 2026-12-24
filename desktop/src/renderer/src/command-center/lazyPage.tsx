import { lazy, Suspense, type ComponentType, type ReactElement, type ReactNode } from 'react';

const waiting: Array<() => Promise<unknown>> = [];

/** A page whose code is not part of the first download. It keeps the props of the page it stands for. */
export function lazyPage<P extends object>(load: () => Promise<ComponentType<P>>, fallback: ReactNode = null): (props: P) => ReactElement {
  const Page = lazy(() => load().then((component) => ({ default: component as ComponentType<object> })));
  waiting.push(load);
  return function LazyPage(props: P) {
    return <Suspense fallback={fallback}><Page {...props} /></Suspense>;
  };
}

/** Brings the pages in one at a time while nothing else happens, so the first click on one does not wait. A failure
 * is left to that click: it asks again and says what went wrong. */
export async function bringPages(idle: () => Promise<void>): Promise<void> {
  while (waiting.length) {
    await idle();
    await waiting.shift()?.().catch(() => undefined);
  }
}

export const whenIdle = (): Promise<void> =>
  new Promise((done) => {
    if (typeof requestIdleCallback === 'function') requestIdleCallback(() => done(), { timeout: 3000 });
    else setTimeout(done, 200);
  });
