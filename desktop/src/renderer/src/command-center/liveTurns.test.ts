// @vitest-environment jsdom
// Two projects answer at the same time: looking at one never stops, empties or mixes the other.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ClientRichBrainTurn } from './apiClient';
import { projectState } from './agentStatus';
import { chatRows, isUnfinished, refreshQueue, settledTurns, upsert, useLiveTurns, type LiveTurnsApi } from './liveTurns';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let root: Root;
let live: LiveTurnsApi;
function Probe(): null {
  live = useLiveTurns();
  return null;
}
beforeEach(() => {
  root = createRoot(document.createElement('div'));
  act(() => root.render(createElement(Probe)));
});
afterEach(() => act(() => root.unmount()));

const turn = (over: Partial<ClientRichBrainTurn>): ClientRichBrainTurn =>
  ({ id: 't', sessionId: 's', role: 'assistant', content: '', toolCalls: [], artifacts: [], createdAt: new Date().toISOString(), ...over });

describe('answers of several projects', () => {
  it('keeps writing the answer of a project while another one starts and ends', () => {
    let alpha!: AbortSignal;
    act(() => { alpha = live.start('chat-a', 'alpha'); });
    act(() => { live.start('chat-b', 'beta'); });
    act(() => live.patch('chat-b', () => ({ delta: 'from beta' })));
    act(() => live.patch('chat-a', (now) => ({ delta: `${now.delta}from alpha` })));
    act(() => live.forget('chat-b'));
    expect(alpha.aborted).toBe(false);
    expect(live.of('chat-a')).toMatchObject({ streaming: true, delta: 'from alpha' });
    expect(live.of('chat-b').streaming).toBe(false);
  });

  it('stops only the conversation it was asked to stop', () => {
    const signals: AbortSignal[] = [];
    act(() => { signals.push(live.start('chat-a', 'alpha'), live.start('chat-b', 'beta')); });
    act(() => live.stop('chat-a'));
    expect(signals.map((signal) => signal.aborted)).toEqual([true, false]);
    expect(live.isStreaming('chat-b')).toBe(true);
  });

  it('keeps an error until it is read, and drops what a finished answer left', () => {
    act(() => { live.start('chat-a'); live.start('chat-b'); });
    act(() => { live.patch('chat-a', () => ({ streaming: false, error: 'no' })); live.patch('chat-b', () => ({ streaming: false })); });
    act(() => { live.settle('chat-a'); live.settle('chat-b'); });
    expect(Object.keys(live.all)).toEqual(['chat-a']);
  });

  it('shows both projects at work', () => {
    act(() => { live.start('chat-a', 'alpha'); live.start('chat-b', 'beta'); });
    const rows = chatRows(live.all);
    expect(['alpha', 'beta', 'gamma'].map((id) => projectState(rows, id))).toEqual(['working', 'working', undefined]);
  });
});

describe('an answer this page is not streaming', () => {
  it('is at work while it is empty and recent, and not when it is written or old', () => {
    expect(isUnfinished(turn({}))).toBe(true);
    expect(isUnfinished(turn({ content: 'done' }))).toBe(false);
    expect(isUnfinished(turn({ role: 'user' }))).toBe(false);
    expect(isUnfinished(turn({ createdAt: '2026-01-01T00:00:00Z' }))).toBe(false);
    expect(chatRows({}, turn({ projectId: 'beta' })).map((row) => row.projectId)).toEqual(['beta']);
  });

  it('is not drawn twice, and its final text replaces the empty one', () => {
    const turns = [turn({ id: 'u', role: 'user', content: 'hi' }), turn({ id: 'a' })];
    expect(settledTurns(turns, true).map((item) => item.id)).toEqual(['u']);
    expect(settledTurns(turns, false)).toHaveLength(2);
    expect(upsert(turns, turn({ id: 'a', content: 'ok' })).map((item) => item.content)).toEqual(['hi', 'ok']);
  });
});

it('refreshes during a steady flow of events and remembers that turns are due', () => {
  vi.useFakeTimers();
  const refresh = vi.fn();
  const queue = refreshQueue(refresh);
  for (let i = 0; i < 10; i += 1) {
    queue.push(i === 0, 1000);
    vi.advanceTimersByTime(300);
  }
  expect(refresh.mock.calls).toEqual([[true], [false]]);
  queue.clear();
  vi.useRealTimers();
});
