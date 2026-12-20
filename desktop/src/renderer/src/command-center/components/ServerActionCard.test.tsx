// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import type { ClientBrainArtifact } from '../apiClient';

const confirmChatAction = vi.hoisted(() => vi.fn());
vi.mock('../apiClient', async (orig) => ({ ...(await orig<typeof import('../apiClient')>()), api: { confirmChatAction } }));

const { ServerActionCard } = await import('./ServerActionCard');

const card = (state: ClientBrainArtifact['actionState'], summary = ''): ClientBrainArtifact => ({
  id: 'a', kind: 'action', title: 'Merge the branch b of Shop into the main branch', summary, actionIndex: 1, actionState: state,
});

let host: HTMLDivElement;
let root: Root;
beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  confirmChatAction.mockReset();
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});
const show = (artifact: ClientBrainArtifact, onToast = vi.fn()): void =>
  act(() => root.render(createElement(ServerActionCard, { artifact, turnId: 't1', onToast })));
const press = async (label: string): Promise<void> => {
  const button = [...host.querySelectorAll('button')].find((b) => b.textContent === label)!;
  await act(async () => {
    button.click();
  });
};

it('names what it will do and waits for the owner, with both buttons', () => {
  show(card('pending'));
  expect(host.textContent).toContain('Merge the branch b of Shop into the main branch');
  expect(host.textContent).toContain('Waiting for you');
  expect([...host.querySelectorAll('button')].map((b) => b.textContent)).toEqual(['Confirm', 'Cancel']);
});

it('confirms with the owner session and then reports what happened, without buttons', async () => {
  confirmChatAction.mockResolvedValue({ ok: true, message: 'Merged b into the main branch of Shop.' });
  show(card('pending'));
  await press('Confirm');
  expect(confirmChatAction).toHaveBeenCalledWith('t1', 1, 'confirm');
  expect(host.textContent).toContain('Merged b into the main branch of Shop.');
  expect(host.querySelectorAll('button')).toHaveLength(0);
});

it('cancel drops the change, and a refused change says why', async () => {
  confirmChatAction.mockResolvedValue({ ok: true, message: 'Dropped.' });
  show(card('pending'));
  await press('Cancel');
  expect(confirmChatAction).toHaveBeenCalledWith('t1', 1, 'cancel');
  expect(host.textContent).toContain('Dropped');

  act(() => root.unmount());
  root = createRoot(host);
  confirmChatAction.mockResolvedValue({ ok: false, message: 'There is no workspace for the branch b.' });
  show(card('pending'));
  await press('Confirm');
  expect(host.textContent).toContain('Failed');
  expect(host.textContent).toContain('There is no workspace for the branch b.');
});

it('shows no buttons for a change that already ran or is too old', () => {
  show(card('done', 'Stopped 1 run(s) in Shop.'));
  expect(host.querySelectorAll('button')).toHaveLength(0);
  expect(host.textContent).toContain('Stopped 1 run(s) in Shop.');
  show(card('expired'));
  expect(host.querySelectorAll('button')).toHaveLength(0);
  expect(host.textContent).toContain('Too old to confirm');
});

it('tells the owner when the server did not answer, and keeps the buttons', async () => {
  confirmChatAction.mockRejectedValue(new Error('Network down'));
  const onToast = vi.fn();
  show(card('pending'), onToast);
  await press('Confirm');
  expect(onToast).toHaveBeenCalledWith('Network down');
  expect(host.textContent).toContain('Confirm');
});
