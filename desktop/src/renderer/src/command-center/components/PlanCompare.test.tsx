// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';

const api = vi.hoisted(() => ({
  chatOptions: vi.fn(),
  launchPlan: vi.fn(),
  listWorkspaceWorktrees: vi.fn(),
}));
vi.mock('../apiClient', async (orig) => ({ ...(await orig<typeof import('../apiClient')>()), api }));

const { PlanCompare } = await import('./PlanCompare');
const { CompareResults } = await import('./AntigravityThreadView');

const ORDER = '---\nmodel: opencode/opencode/a-free\nkind: file\nfiles:\n- NOTES.md\n---\nGOAL: notes.';
const OPTIONS = {
  clis: [{ id: 'opencode', label: 'OpenCode', available: true, models_open: false, efforts: [], models: ['opencode/a-free', 'opencode/b-free', 'opencode/paid'] }],
};

let host: HTMLDivElement;
let root: Root;
beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  Object.values(api).forEach((mock) => mock.mockReset());
  api.chatOptions.mockResolvedValue(OPTIONS);
  let n = 0;
  api.launchPlan.mockImplementation(async () => {
    n += 1;
    return { runId: `run${n}`, tasks: [{ taskId: `t${n}`, title: 'Notes', agent: 'Docs' }] };
  });
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

async function press(onLaunched = vi.fn(), onToast = vi.fn(), projectId: string | null = 'p1'): Promise<{ onLaunched: typeof onLaunched; onToast: typeof onToast }> {
  act(() => root.render(createElement(PlanCompare, { projectId: projectId ?? undefined, goal: 'Notes', orders: [ORDER], onLaunched, onToast })));
  await act(async () => {
    host.querySelector('button')!.click();
  });
  await act(async () => {
    await Promise.resolve();
  });
  return { onLaunched, onToast };
}

it('starts the same plan twice, each with its own free model, and tells the card which is which', async () => {
  const { onLaunched } = await press();
  expect(api.launchPlan).toHaveBeenCalledTimes(2);
  const models = api.launchPlan.mock.calls.map(([body]) => /^model: (.+)$/m.exec((body as { orders: string[] }).orders[0]!)![1]);
  expect(models).toEqual(['opencode/opencode/a-free', 'opencode/opencode/b-free']);
  expect(onLaunched).toHaveBeenCalledWith([
    { taskId: 't1', title: 'Notes', status: 'running', runId: 'run1', model: 'a-free' },
    { taskId: 't2', title: 'Notes', status: 'running', runId: 'run2', model: 'b-free' },
  ]);
});

it('keeps the run that started and names the one that did not', async () => {
  let n = 0;
  api.launchPlan.mockImplementation(async () => {
    n += 1;
    if (n === 2) throw new Error('database said no');
    return { runId: 'run1', tasks: [{ taskId: 't1', title: 'Notes', agent: 'Docs' }] };
  });
  const { onLaunched, onToast } = await press();
  expect(onLaunched).toHaveBeenCalledWith([{ taskId: 't1', title: 'Notes', status: 'running', runId: 'run1', model: 'a-free' }]);
  expect(onToast).toHaveBeenCalledWith('Could not start b-free: database said no');
});

it('says so, and starts nothing, when the server has fewer than two free models', async () => {
  api.chatOptions.mockResolvedValue({ clis: [{ ...OPTIONS.clis[0]!, models: ['opencode/a-free'] }] });
  const { onToast, onLaunched } = await press();
  expect(api.launchPlan).not.toHaveBeenCalled();
  expect(onLaunched).not.toHaveBeenCalled();
  expect(onToast).toHaveBeenCalledWith(expect.stringContaining('two free models'));
});

it('asks for a project before starting anything', async () => {
  const { onToast } = await press(vi.fn(), vi.fn(), null);
  expect(api.chatOptions).not.toHaveBeenCalled();
  expect(onToast).toHaveBeenCalledWith(expect.stringContaining('Choose a project'));
});

it('shows one column per model, with the branch buttons only on finished work', () => {
  const done = { taskId: 't1', title: 'Notes', status: 'done', summary: 'succeeded; branch=Some("work/aa/task-notes"); files=[]', model: 'a-free', runId: 'r1' };
  const running = { taskId: 't2', title: 'Notes', status: 'running', model: 'b-free', runId: 'r2' };
  const html = renderToStaticMarkup(createElement(CompareResults, { tasks: [done, running], projectId: 'p1' }));
  expect(html).toContain('Same plan, 2 models');
  expect(html).toContain('a-free');
  expect(html).toContain('b-free');
  expect(html.match(/See changes/g)).toHaveLength(1);
  expect(html).toContain('work/aa/task-notes');
});
