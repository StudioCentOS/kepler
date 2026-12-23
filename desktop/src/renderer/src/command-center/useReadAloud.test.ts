// @vitest-environment jsdom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useReadAloud, type ReadAloud } from './useReadAloud';

const speak = vi.hoisted(() => vi.fn());
vi.mock('./apiClient', () => ({ api: { getSpeech: () => Promise.resolve({ available: true }), speak } }));

const played: string[] = [];
class FakeAudio {
  onended: (() => void) | null = null;
  constructor(private url: string) {}
  play(): Promise<void> {
    played.push(`play ${this.url}`);
    return Promise.resolve();
  }
  pause(): void {
    played.push(`pause ${this.url}`);
  }
}

let voice: ReadAloud;
let root: Root;
const failed = vi.fn();
const settle = () => act(async () => void (await new Promise((done) => setTimeout(done, 0))));

beforeEach(async () => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  played.length = 0;
  let count = 0;
  vi.stubGlobal('Audio', FakeAudio);
  URL.createObjectURL = () => `blob:${(count += 1)}`;
  URL.revokeObjectURL = () => undefined;
  root = createRoot(document.createElement('div'));
  act(() => root.render(createElement(function Page() { voice = useReadAloud(failed); return null; })));
  await settle();
});
afterEach(() => act(() => root.unmount()));

it('says the short form of an answer, and stops when asked', async () => {
  speak.mockResolvedValue({ wav: btoa('RIFF') });
  act(() => voice.say('Done. Saved. And more.'));
  await settle();
  expect(speak).toHaveBeenLastCalledWith('Done. Saved.');
  expect([voice.available, voice.speaking, played]).toEqual([true, true, ['play blob:1']]);
  act(() => voice.hush());
  expect([voice.speaking, played.at(-1)]).toEqual([false, 'pause blob:1']);
});

it('stays silent when it was stopped before the voice was ready', async () => {
  let ready: (value: { wav: string }) => void = () => undefined;
  speak.mockReturnValue(new Promise((done) => { ready = done; }));
  act(() => voice.say('Done.'));
  act(() => voice.hush());
  ready({ wav: btoa('RIFF') });
  await settle();
  expect(played).toEqual([]);
});

it('says that the voice did not answer', async () => {
  speak.mockRejectedValue(new Error('The voice did not answer.'));
  act(() => voice.say('Done.'));
  await settle();
  expect(failed).toHaveBeenCalledWith('The voice did not answer.');
  expect(voice.speaking).toBe(false);
});
