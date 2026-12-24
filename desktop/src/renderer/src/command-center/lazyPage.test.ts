// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { bringPages, lazyPage } from './lazyPage';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('shows the wait, then the page with its props, and a page that fails to come early does not stop the others', async () => {
  const early = vi.fn(async () => (({ name }: { name: string }) => createElement('p', null, `Hello ${name}`)));
  const broken = vi.fn(async () => { throw new Error('gone'); });
  lazyPage(broken);
  const Page = lazyPage<{ name: string }>(early, 'Loading');
  const order: string[] = [];
  await bringPages(async () => { order.push('idle'); });
  expect(order).toHaveLength(2);
  expect(broken).toHaveBeenCalledOnce();
  expect(early).toHaveBeenCalledOnce();

  const host = document.createElement('div');
  const root = createRoot(host);
  act(() => root.render(createElement(Page, { name: 'Ada' })));
  expect(host.textContent).toBe('Loading');
  await act(async () => undefined);
  expect(host.textContent).toBe('Hello Ada');
  act(() => root.unmount());
});
