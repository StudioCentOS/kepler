// @vitest-environment jsdom
// Undo puts back the whole file: when it changed after the edit, the later work goes too, so the owner is asked.
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

vi.mock('../apiClient', async (actual) => {
  const real = await actual<typeof import('../apiClient')>();
  return { ...real, api: { ...real.api, applyDiffHunk: vi.fn(async () => ({ ok: true, filePath: 'a.ts', checkpointId: 'cp-1' })), updateDiffHunkStatus: vi.fn(async () => ({ ok: true })) } };
});
import type { ClientBrainArtifact } from '../apiClient';
import { ArtifactCard, type RewindOutcome } from './AntigravityThreadView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let host: HTMLDivElement;
let root: Root;
const artifact = { id: 'art', kind: 'diff', title: 'Edit', summary: '', diffs: [{ id: 'h1', filePath: 'a.ts', before: '', after: 'new', summary: '', status: 'pending' }] } as unknown as ClientBrainArtifact;
const click = async (find: string | RegExp): Promise<void> => {
  const button = typeof find === 'string' ? host.querySelector<HTMLButtonElement>(find) : [...host.querySelectorAll('button')].find((item) => find.test(item.textContent ?? ''));
  await act(async () => { button!.click(); });
};
const UNDO = '[title^="Undo this edit"]';

async function accepted(existed: boolean, ...outcomes: RewindOutcome[]) {
  const rewind = vi.fn(async (): Promise<RewindOutcome> => outcomes.shift()!);
  const checkpoints = [{ id: 'cp-1', sessionId: 's', label: '', files: [{ filePath: 'a.ts', existed, content: '' }], createdAt: '' }];
  await act(async () => root.render(<ArtifactCard artifact={artifact} verticals={[]} checkpoints={checkpoints} onRewindCheckpoint={rewind} onToast={() => undefined} />));
  await click(/Accept/);
  return rewind;
}

beforeEach(() => {
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) { this.open = true; };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) { this.open = false; this.dispatchEvent(new Event('close')); };
  host = document.createElement('div');
  root = createRoot(host);
});
afterEach(() => act(() => root.unmount()));

it('undoes at once a file that is as the edit left it', async () => {
  const rewind = await accepted(true, 'done');
  await click(UNDO);
  expect(rewind.mock.calls).toEqual([['cp-1', false, true]]);
  expect(host.querySelector('dialog')).toBeNull();
  expect(host.textContent).not.toContain('Applied');
});

it('asks when the file changed after the edit, and goes on only with a yes', async () => {
  const rewind = await accepted(true, 'changed', 'done');
  await click(UNDO);
  expect(host.querySelector('dialog')?.textContent).toMatch(/changed after this edit.*Written over with the copy kept before the edit: a\.ts/);
  expect(rewind).toHaveBeenCalledTimes(1);
  expect(host.textContent).toContain('Applied');
  await click('dialog .cc-btn-danger');
  expect(rewind.mock.calls[1]).toEqual(['cp-1', false, false]);
  expect(host.textContent).not.toContain('Applied');
});

it('says a file the edit created is deleted', async () => {
  await accepted(false, 'changed');
  await click(UNDO);
  expect(host.querySelector('dialog')?.textContent).toContain('Deleted, because the edit created them: a.ts');
});

it('keeps the edit as applied when the undo failed', async () => {
  await accepted(true, 'failed');
  await click(UNDO);
  expect(host.textContent).toContain('Applied');
});

it('takes back the edits accepted later on the same file, and not the ones before', async () => {
  const rewind = vi.fn(async (): Promise<RewindOutcome> => 'done');
  const diffs = ['h1', 'h2', 'h3'].map((id, at) => ({ id, filePath: 'a.ts', before: '', after: id, summary: '', status: 'accepted', checkpointId: `cp-${at}` }));
  const checkpoints = diffs.map((hunk, at) => ({ id: hunk.checkpointId, sessionId: 's', label: '', files: [], createdAt: `2026-01-01T00:0${at}:00Z` }));
  await act(async () => root.render(<ArtifactCard artifact={{ ...artifact, diffs } as unknown as ClientBrainArtifact} verticals={[]} checkpoints={checkpoints} onRewindCheckpoint={rewind} onToast={() => undefined} />));
  await act(async () => host.querySelectorAll<HTMLButtonElement>(UNDO)[1]!.click());
  expect(rewind).toHaveBeenCalledWith('cp-1', false, true);
  expect(host.querySelectorAll(UNDO)).toHaveLength(1);
});

it('says that it cannot tell when the copy does not know what the edit left', async () => {
  await accepted(true, 'changed');
  await click(UNDO);
  expect(host.querySelector('dialog')?.textContent).toContain('Kepler cannot tell if the file changed after this edit.');
});
