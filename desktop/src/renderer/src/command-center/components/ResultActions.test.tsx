// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeAll, beforeEach, expect, it, vi } from 'vitest';

const api = vi.hoisted(() => ({
  listWorkspaceWorktrees: vi.fn(),
  getWorkspaceWorktreeDiff: vi.fn(),
  mergeWorkspaceWorktree: vi.fn(),
  removeWorkspaceWorktree: vi.fn(),
}));
vi.mock('../apiClient', async (orig) => ({ ...(await orig<typeof import('../apiClient')>()), api }));

const { ResultActions, diffStats } = await import('./ResultActions');

const DIFF = ['diff --git a/a.rs b/a.rs', '--- a/a.rs', '+++ b/a.rs', '@@ -1 +1,2 @@', '-old', '+new', '+more', 'diff --git a/b.rs b/b.rs', '+++ b/b.rs', '+x'].join('\n');

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  Object.values(api).forEach((mock) => mock.mockReset());
  api.listWorkspaceWorktrees.mockResolvedValue({ attached: true, worktrees: [{ branch: 'work/ab12-task', path: '/w/task' }] });
  api.getWorkspaceWorktreeDiff.mockResolvedValue({ ok: true, branch: 'work/ab12-task', mainBranch: 'main', status: '', diff: DIFF, commitCount: 1 });
  api.mergeWorkspaceWorktree.mockResolvedValue({ ok: true, mergedBranch: 'work/ab12-task', mainBranch: 'main', output: '' });
  api.removeWorkspaceWorktree.mockResolvedValue({ ok: true });
});

function mount(branch = 'work/ab12-task'): { host: HTMLElement; press: (label: string) => Promise<void> } {
  const host = document.createElement('div');
  document.body.append(host);
  act(() => createRoot(host).render(createElement(ResultActions, { projectId: 'p1', branch })));
  const press = async (label: string): Promise<void> => {
    const button = [...host.querySelectorAll('button')].find((item) => item.textContent?.includes(label));
    if (!button) throw new Error(`no button "${label}"`);
    await act(async () => {
      button.click();
    });
  };
  return { host, press };
}

it('counts files and lines the way a person reads them', () => {
  expect(diffStats(DIFF)).toEqual({ files: 2, added: 3, removed: 1 });
  expect(diffStats('')).toEqual({ files: 0, added: 0, removed: 0 });
});

it('shows what changed before anything is merged', async () => {
  const { host, press } = mount();
  await press('See changes');
  expect(host.textContent).toContain('2 files, +3 −1, 1 commit ahead of main');
  expect(host.querySelector('pre')?.textContent).toContain('+new');
  expect(api.mergeWorkspaceWorktree).not.toHaveBeenCalled();
});

it('merges only after a second, explicit press', async () => {
  const { host, press } = mount();
  await press('Merge');
  expect(api.mergeWorkspaceWorktree).not.toHaveBeenCalled();
  await press('Yes, merge');
  expect(api.mergeWorkspaceWorktree).toHaveBeenCalledWith('/w/task', undefined, 'p1');
  expect(host.textContent).toContain('Merged into main.');
});

it('discards only after a second press, and cancel backs out', async () => {
  const { host, press } = mount();
  await press('Discard');
  await press('Cancel');
  expect(host.textContent).not.toContain('Yes, throw this work away');
  await press('Discard');
  await press('Yes, throw this work away');
  expect(api.removeWorkspaceWorktree).toHaveBeenCalledWith('/w/task', 'p1');
  expect(host.textContent).toContain('Discarded.');
});

it('says so when the workspace is gone instead of failing silently', async () => {
  api.listWorkspaceWorktrees.mockResolvedValue({ attached: true, worktrees: [] });
  const { host, press } = mount();
  await press('See changes');
  expect(host.querySelector('[role="alert"]')?.textContent).toContain('merged or removed already');
});
