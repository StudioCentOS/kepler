// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';

const launchPlan = vi.hoisted(() => vi.fn(async () => ({ runId: 'r1', tasks: [{ taskId: 't1', title: 'Order 1', agent: 'Backend Engineering' }] })));
vi.mock('../apiClient', async (orig) => {
  const actual = await orig<typeof import('../apiClient')>();
  return { ...actual, api: { ...actual.api, launchPlan } };
});

const { PlanLaunch } = await import('./AntigravityThreadView');

let host: HTMLDivElement;
let root: Root;
const settle = async (): Promise<void> => {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
};
const render = (autoLaunch: boolean, onLaunched: (tasks: unknown[]) => void = vi.fn()): (tasks: unknown[]) => void => {
  act(() => root.render(createElement(PlanLaunch, { projectId: 'p1', goal: 'Ship', orders: ['order text'], autoLaunch, onLaunched, onToast: vi.fn() })));
  return onLaunched;
};

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  launchPlan.mockClear();
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

it('starts the workers by itself when the owner asked for the work in chat, and only once', async () => {
  const onLaunched = render(true);
  await settle();
  expect(launchPlan).toHaveBeenCalledTimes(1);
  expect(launchPlan).toHaveBeenCalledWith({ projectId: 'p1', goal: 'Ship', orders: ['order text'], save: true });
  expect(onLaunched).toHaveBeenCalledWith([expect.objectContaining({ taskId: 't1', runId: 'r1' })]);
  render(true, onLaunched);
  await settle();
  expect(launchPlan).toHaveBeenCalledTimes(1);
});

it('waits for the click when the owner only asked for a plan', async () => {
  render(false);
  await settle();
  expect(launchPlan).not.toHaveBeenCalled();
  act(() => host.querySelector('button')!.click());
  await settle();
  expect(launchPlan).toHaveBeenCalledTimes(1);
});

it('keeps the reason on the card when the launch is refused, and clears it on the next try', async () => {
  launchPlan.mockRejectedValueOnce(new Error('Attach a local folder to this project before launching workers.'));
  render(false);
  act(() => host.querySelector('button')!.click());
  await settle();
  const alert = host.querySelector('[role="alert"]');
  expect(alert?.textContent).toContain('Attach a local folder to this project before launching workers.');
  act(() => host.querySelector('button')!.click());
  await settle();
  expect(host.querySelector('[role="alert"]')).toBeNull();
});
