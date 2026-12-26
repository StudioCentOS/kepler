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
vi.mock('../components/vault/GraphPane', () => ({ GraphPane: () => null, graphGroups: () => [], VAULT_COLORS: {}, cssColor: String }));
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
  expect(host.querySelector<HTMLTextAreaElement>('[aria-label="Note name"]')?.value).toBe('Rules');
  expect(host.querySelector('[aria-label="Import into"]')).toBeNull();
  // The note gets the width; its properties open on request.
  expect(host.querySelector('aside[aria-label="Links and properties"]')).toBeNull();
  act(() => root.unmount());
  host.remove();
});

const mount = async (props: Partial<Parameters<typeof BrainVault>[0]> = {}) => {
  window.innerWidth = 1440;
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  const projects = [{ id: 'p1', name: 'One' }, { id: 'p2', name: 'Two' }] as Project[];
  const draw = (more: Partial<Parameters<typeof BrainVault>[0]> = {}) => act(async () => root.render(createElement(BrainVault, { projects, activeProjectId: 'p1', onToast: vi.fn(), ...props, ...more })));
  await draw();
  return { host, draw, end: () => { act(() => root.unmount()); host.remove(); } };
};
const answer = (...notes: ReturnType<typeof note>[]) => ({ teamId: null, agents: [], ownerVisible: true, unavailable: [], notes });

it('shows the name of a note as its title, with its folder above, and folders closed but for its own', async () => {
  localStorage.clear();
  getBrainNotes.mockResolvedValue(answer(note('a', 'owner', 'Work/Plans/HOME'), note('b', 'owner', 'Life/Diary')));
  const { host, end } = await mount();
  expect(host.querySelector<HTMLTextAreaElement>('[aria-label="Note name"]')?.value).toBe('HOME');
  expect(host.querySelector('.kp-note > p')?.textContent).toBe('Yours / Work / Plans');
  expect(host.querySelector('.kp-files-note[aria-current]')?.textContent).toBe('HOME');
  expect([...host.querySelectorAll('.kp-files-note')].map((row) => row.textContent)).not.toContain('Diary');
  end();
});

it('starts from the list on a phone, and puts it away when a note opens', async () => {
  localStorage.clear();
  getBrainNotes.mockResolvedValue(answer(note('a', 'owner', 'Mine')));
  const { host, end } = await mount();
  end();
  window.innerWidth = 390;
  const phone = document.createElement('div');
  document.body.append(phone);
  const root = createRoot(phone);
  await act(async () => root.render(createElement(BrainVault, { projects: [{ id: 'p1', name: 'One' } as Project], activeProjectId: 'p1', onToast: vi.fn() })));
  expect(phone.querySelector('[aria-label="Files"]')).not.toBeNull();
  await act(async () => phone.querySelector<HTMLElement>('.kp-files-note')!.click());
  expect(phone.querySelector('aside[aria-label="Files"]')).toBeNull();
  expect(phone.querySelector<HTMLTextAreaElement>('[aria-label="Note name"]')?.value).toBe('Mine');
  act(() => root.unmount());
  phone.remove();
  expect(host.isConnected).toBe(false);
});

it('never shows the notes of a project already left, however late they come', async () => {
  localStorage.clear();
  let late: (value: unknown) => void = () => undefined;
  getBrainNotes.mockImplementation((id: string) => (id === 'p1' ? new Promise((done) => { late = done; }) : Promise.resolve(answer(note('b', 'project', 'Of two')))));
  const { host, draw, end } = await mount();
  await draw({ activeProjectId: 'p2' });
  await act(async () => late(answer(note('a', 'project', 'Of one'))));
  expect(host.querySelector<HTMLTextAreaElement>('[aria-label="Note name"]')?.value).toBe('Of two');
  end();
});
