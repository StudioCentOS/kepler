// @vitest-environment jsdom
// Choosing another project, or hiding the panel, must never end the program that runs in a terminal.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const server = vi.hoisted(() => ({ alive: new Set<string>(), looking: new Set<string>(), made: 0, places: 99 }));
vi.mock('@xterm/xterm/css/xterm.css', () => ({}));
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class { fit(): void {} } }));
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    cols = 80; rows = 24;
    loadAddon(): void {} open(): void {} reset(): void {} clear(): void {} writeln(): void {} write(): void {} focus(): void {} dispose(): void {}
    onData(): { dispose: () => void } { return { dispose: () => undefined }; }
    onResize(): { dispose: () => void } { return { dispose: () => undefined }; }
  },
}));
vi.mock('../apiClient', () => {
  class ApiError extends Error {
    constructor(public status: number, message: string) { super(message); }
  }
  return {
    ApiError,
    api: {
      createWebPtySession: vi.fn(async ({ projectId }: { projectId?: string }) => {
        if (server.alive.size >= server.places) throw new ApiError(429, 'Every terminal place is taken.');
        const id = `${projectId}-${(server.made += 1)}`;
        server.alive.add(id);
        return { ok: true, session: { id, cwdLabel: projectId, mode: 'pty', createdAt: '' } };
      }),
      listWebPtySessions: vi.fn(async () => ({
        sessions: [...server.alive].map((id) => ({ id, cwdLabel: id, projectId: id.split('-')[0], running: true, createdAt: '2026-01-01T10:00:00Z' })),
      })),
      resizeWebPtySession: vi.fn(async (id: string) => {
        if (!server.alive.has(id)) throw new ApiError(404, 'gone');
        return { ok: true };
      }),
      closeWebPtySession: vi.fn(async (id: string) => ({ ok: server.alive.delete(id) })),
    },
    connectWebPty: (id: string, on: { onReady?: (info: object) => void }) => {
      server.looking.add(id);
      queueMicrotask(() => on.onReady?.({ id, cwdLabel: id, mode: 'pty' }));
      return { sendInput: () => undefined, resize: () => undefined, close: () => server.looking.delete(id) };
    },
  };
});
import { LiveWebTerminal } from './LiveWebTerminal';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let host: HTMLDivElement;
let root: Root;
const look = async (projectId: string): Promise<void> => {
  await act(async () => { root.render(createElement(LiveWebTerminal, { projectId, projectNames: { alpha: 'Alpha', beta: 'Beta' }, onClose: () => undefined })); });
};
const press = async (label: string): Promise<void> => {
  await act(async () => { host.querySelector<HTMLButtonElement>(`[aria-label="${label}"], [title="${label}"]`)!.click(); });
};

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', class { observe(): void {} disconnect(): void {} });
  localStorage.clear();
  server.alive.clear(); server.looking.clear(); server.made = 0; server.places = 99;
  host = document.createElement('div');
  root = createRoot(host);
});
afterEach(() => act(() => root.unmount()));

it('leaves the terminal of a project running when another project is chosen, and finds it again', async () => {
  await look('alpha');
  await look('beta');
  expect([...server.alive]).toEqual(['alpha-1', 'beta-2']);
  expect([...server.looking]).toEqual(['beta-2']);
  await look('alpha');
  expect([...server.looking]).toEqual(['alpha-1']);
  expect(server.made).toBe(2);
});

it('leaves it running when the panel is hidden', async () => {
  await look('alpha');
  act(() => root.unmount());
  expect([...server.alive]).toEqual(['alpha-1']);
  root = createRoot(host);
  await look('alpha');
  expect(server.made).toBe(1);
});

it('ends it only when asked, and opens a new one when the kept one is gone', async () => {
  await look('alpha');
  await look('beta');
  await press('End terminal');
  expect([...server.alive]).toEqual(['alpha-1']);
  server.alive.clear();
  await look('alpha');
  expect([...server.alive]).toEqual(['alpha-3']);
});

it('says which terminals are open, and where, when there is no place left', async () => {
  server.places = 2;
  await look('alpha');
  await look('beta');
  await look('gamma');
  expect([...server.alive]).toEqual(['alpha-1', 'beta-2']);
  expect(host.querySelector('[aria-label="Open terminals"]')?.textContent).toMatch(/Alpha.*program running.*Beta/);
  await press('End the terminal of Beta');
  expect([...server.alive]).toEqual(['alpha-1', 'gamma-3']);
  expect(host.querySelector('[aria-label="Open terminals"]')).toBeNull();
});
