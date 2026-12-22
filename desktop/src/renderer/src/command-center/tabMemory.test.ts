// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { forgetTab, useReopenedConversation, useTabState } from './tabMemory';

let root: Root;
const open = vi.fn();
const isView = (value: unknown): value is 'board' | 'tree' => value === 'board' || value === 'tree';
let setView: (view: 'board' | 'tree') => void;
let view = '';
function Chat({ user = 'u1', id }: { user?: string; id: string | null }): null {
  useReopenedConversation(user, id, open);
  return null;
}
function View(): null {
  [view, setView] = useTabState<'board' | 'tree'>('view', 'board', isView);
  return null;
}
const mount = (): void => { root = createRoot(document.createElement('div')); };
const reload = (): void => { act(() => root.unmount()); mount(); };

beforeEach(() => {
  sessionStorage.clear();
  open.mockReset();
  mount();
});
afterEach(() => act(() => root.unmount()));

it('opens the same conversation after a reload, even when the first draw has none', () => {
  act(() => root.render(createElement(Chat, { id: null })));
  act(() => root.render(createElement(Chat, { id: 's1' })));
  expect(open).not.toHaveBeenCalled();
  reload();
  act(() => root.render(createElement(Chat, { id: null })));
  reload();
  act(() => root.render(createElement(Chat, { id: null })));
  expect(open.mock.calls).toEqual([['s1'], ['s1']]);
});

it('stays on a new chat, and never opens the conversation of someone else', () => {
  act(() => root.render(createElement(Chat, { id: 's1' })));
  act(() => root.render(createElement(Chat, { id: 's2' })));
  reload();
  act(() => root.render(createElement(Chat, { user: 'u2', id: null })));
  expect(open).not.toHaveBeenCalled();
  reload();
  act(() => root.render(createElement(Chat, { id: 's2' })));
  open.mockReset();
  act(() => root.render(createElement(Chat, { id: null })));
  reload();
  act(() => root.render(createElement(Chat, { id: null })));
  expect(open).not.toHaveBeenCalled();
});

it('keeps the view that was open, and turns away one that no longer exists', () => {
  act(() => root.render(createElement(View)));
  act(() => setView('tree'));
  reload();
  act(() => root.render(createElement(View)));
  expect(view).toBe('tree');
  reload();
  forgetTab();
  act(() => root.render(createElement(View)));
  expect(view).toBe('board');
  reload();
  sessionStorage.setItem('kepler:tab:view', '"gone"');
  act(() => root.render(createElement(View)));
  expect(view).toBe('board');
});
