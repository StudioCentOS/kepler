// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useConversationProject } from './useConversationProject';

let root: Root;
const follow = vi.fn();
const sessions = [{ id: 's1', projectId: 'alpha' }, { id: 's2', projectId: 'beta' }, { id: 's3' }];
function Probe({ id, list }: { id: string | null; list: typeof sessions }): null {
  useConversationProject(id, list, follow);
  return null;
}
const show = (id: string | null, list = sessions): void => act(() => root.render(createElement(Probe, { id, list })));

beforeEach(() => {
  follow.mockReset();
  root = createRoot(document.createElement('div'));
});
afterEach(() => act(() => root.unmount()));

it('moves to the project of each conversation that is opened', () => {
  show('s1');
  show('s2');
  expect(follow.mock.calls).toEqual([['alpha'], ['beta']]);
});

it('moves once the list of conversations arrives, and does not undo a choice when it is read again', () => {
  show('s1', []);
  expect(follow).not.toHaveBeenCalled();
  show('s1');
  show('s1', [...sessions]);
  expect(follow.mock.calls).toEqual([['alpha']]);
});

it('stays where it is for a chat without a project', () => {
  show('s3');
  show(null);
  expect(follow).not.toHaveBeenCalled();
});
