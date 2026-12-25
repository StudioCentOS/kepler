// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { AgentHistory, HistoryAgent, HistoryMeasure } from '../../../../shared/terminals';
import { api } from '../apiClient';
import { AgentsHistory } from './AgentsHistory';

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
afterEach(() => vi.restoreAllMocks());

const none: HistoryMeasure = { value: null, events: [] };
const agent = (id: string, more: Partial<HistoryAgent> = {}): HistoryAgent =>
  ({ id, projects: ['shop'], lead: false, orders: none, closed: none, reopened: none, proof: none, unanswered: none, errors: none, votes: none, ...more });

const told: AgentHistory = {
  available: true,
  here: 'desk',
  cut: false,
  machines: [{ name: 'desk', readAt: '2026-03-01T10:00:00Z', partial: false }, { name: 'far', readAt: null, partial: true }],
  agents: [
    agent('desk/t1', { errors: { value: 1, events: [{ id: 'e1', at: '2026-03-01T10:00:00Z', about: 'Bash', text: null }] }, reopened: { value: 0, events: [] } }),
    agent('far/t9', { projects: ['bakery'] }),
  ],
  messages: [
    { id: 'm1', at: '2026-03-01T10:00:00Z', from: 'far/t9', to: 'desk/t1', author: null, project: 'shop', text: 'is the bread ready?', letters: 19, arrived: true, answeredAfter: null },
    { id: 'm2', at: '2026-03-01T10:05:00Z', from: null, to: 'desk/t1', author: 'person', project: 'shop', text: null, letters: 40, arrived: true, answeredAfter: null },
  ],
};

const page = async (): Promise<HTMLElement> => {
  const at = document.createElement('div');
  const terminal = { id: 't1', name: 'baker', agent: 'a', place: null, folder: null, status: 'idle' };
  await act(async () => { createRoot(at).render(createElement(AgentsHistory, { terminals: [terminal], onNow: () => undefined })); });
  return at;
};
const click = async (button: Element | null | undefined): Promise<void> => {
  await act(async () => { (button as HTMLButtonElement).click(); });
};
const named = (at: HTMLElement, text: string): Element | undefined =>
  [...at.querySelectorAll('button')].find((button) => button.textContent?.includes(text));

it('shows the conversation of an agent, and says what was not measured', async () => {
  vi.spyOn(api, 'agentHistory').mockResolvedValue(told);
  const at = await page();
  expect(at.textContent).toContain('Not measured in full: far');
  await click(named(at, 'baker'));
  expect(at.textContent).toContain('is the bread ready?');
  expect(at.textContent).toContain('40 letters, words not kept');
  // A gap is said in words, and a zero that was looked for is a zero.
  expect(named(at, 'Closed with a proof')?.textContent).toBe('not measuredClosed with a proof');
  expect(named(at, 'Opened again')?.textContent).toBe('0Opened again');
});

it('opens a number and shows the events it is made of', async () => {
  vi.spyOn(api, 'agentHistory').mockResolvedValue(told);
  const at = await page();
  await click(named(at, 'baker'));
  await click(named(at, 'Errors of tools'));
  expect(at.querySelector('.kp-past-score ol')?.textContent).toContain('Bash');
});

it('says when nothing is kept, and asks again after an error', async () => {
  const ask = vi.spyOn(api, 'agentHistory').mockRejectedValueOnce(new Error('The history was not read.'));
  ask.mockResolvedValue({ ...told, available: false, agents: [], messages: [], machines: [] });
  const at = await page();
  expect(at.querySelector('[role="alert"]')?.textContent).toContain('The history was not read.');
  await click(named(at, 'Try again'));
  expect(at.querySelector('[role="alert"]')).toBeNull();
  expect(at.textContent).toContain('No history is kept');
});
