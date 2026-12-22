// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { api } from '../apiClient';
import { useLaunchedTasks } from './AntigravityThreadView';

it('reads the state of the work as soon as the card opens, not after the first turn of the clock', async () => {
  vi.useFakeTimers();
  const read = vi.spyOn(api, 'planTasks').mockResolvedValue({ tasks: [{ taskId: 't', status: 'done' }] } as never);
  let shown = '';
  const started = [{ taskId: 't', title: 'T', status: 'running' }] as Parameters<typeof useLaunchedTasks>[1];
  const Probe = (): null => {
    shown = useLaunchedTasks('kp-plan:test', started)[0][0].status;
    return null;
  };
  const root = createRoot(document.createElement('div'));
  await act(async () => root.render(createElement(Probe)));
  expect(read).toHaveBeenCalledTimes(1);
  expect(shown).toBe('done');
  act(() => root.unmount());
  vi.useRealTimers();
});

it('reads a failed order once when the card opens: another window may have had it reviewed again', async () => {
  vi.useFakeTimers();
  window.localStorage.setItem('kp-plan:failed', JSON.stringify([{ taskId: 'f', title: 'F', status: 'failed' }]));
  const read = vi.spyOn(api, 'planTasks').mockReset().mockResolvedValue({ tasks: [{ taskId: 'f', status: 'done' }] } as never);
  let shown = '';
  const Probe = (): null => {
    shown = useLaunchedTasks('kp-plan:failed', [])[0][0].status;
    return null;
  };
  const root = createRoot(document.createElement('div'));
  await act(async () => root.render(createElement(Probe)));
  await act(async () => vi.advanceTimersByTimeAsync(9000));
  expect(read).toHaveBeenCalledTimes(1);
  expect(shown).toBe('done');
  act(() => root.unmount());
  vi.useRealTimers();
});
