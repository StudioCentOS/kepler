// @vitest-environment jsdom
// A Brain opens on a note to read, and importing stays closed until asked for.
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeAll, expect, it, vi } from 'vitest';
import type { Project } from '../../../../shared/commandCenter';

const note = (id: string, scope: string, title: string) => ({ id, scope, scopeId: 's', kind: 'context', title, content: 'text', tags: [], status: 'active', version: 1, sourceEntryId: null, updatedAt: '' });
const getBrainNotes = vi.hoisted(() => vi.fn());
vi.mock('../apiClient', async (orig) => {
  const actual = await orig<typeof import('../apiClient')>();
  return { ...actual, api: { ...actual.api, getBrainNotes } };
});

// The canvas and the editor need a real browser; this test is about what opens.
vi.mock('../components/vault/GraphPane', () => ({ GraphPane: () => null, VAULT_COLORS: {} }));
vi.mock('../components/vault/NoteEditor', () => ({ NoteEditor: () => null }));

const { BrainVault } = await import('./BrainVault');

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

it('opens on the first note of the project, with the import closed', async () => {
  getBrainNotes.mockResolvedValue({ teamId: null, agents: [], ownerVisible: false, unavailable: [], notes: [note('a', 'owner', 'Mine'), note('b', 'project', 'Rules')] });
  window.innerWidth = 1440;
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  act(() => root.render(createElement(BrainVault, { projects: [{ id: 'p1', name: 'One' } as Project], activeProjectId: 'p1', onToast: vi.fn() })));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(host.querySelector<HTMLInputElement>('[aria-label="Note name"]')?.value).toBe('Rules');
  expect(host.querySelector('[aria-label="Import into"]')).toBeNull();
  // The note gets the width; its properties open on request.
  expect(host.querySelector('aside[aria-label="Links and properties"]')).toBeNull();
  act(() => root.unmount());
  host.remove();
});
