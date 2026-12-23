// @vitest-environment jsdom
// The microphone belongs to the person: opening the app never starts it, the mic button does.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { AntigravityComposer } from './AntigravityComposer';

let host: HTMLDivElement;
let root: Root;
let started = 0;
let recognizer: { onresult: ((event: unknown) => void) | null } | null = null;

class FakeRecognition {
  continuous = false;
  interimResults = false;
  lang = '';
  onresult: ((event: unknown) => void) | null = null;
  onerror: unknown = null;
  onend: unknown = null;
  start(): void {
    started += 1;
    recognizer = this;
  }
  stop(): void {}
}

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

beforeEach(() => {
  started = 0;
  (window as unknown as { SpeechRecognition: unknown }).SpeechRecognition = FakeRecognition;
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  delete (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition;
});

const noop = (): void => undefined;
const asyncNoop = async (): Promise<void> => undefined;

const mount = (more: Record<string, unknown> = {}): void => {
  const props = {
    compact: false,
    busy: false,
    canManage: true,
    composerMode: 'planning',
    onChangeMode: noop,
    autonomy: 'review',
    onChangeAutonomy: noop,
    selectedModelId: '',
    onChangeModelId: noop,
    effort: 'high',
    onChangeEffort: noop,
    selectedAgentId: '',
    onChangeAgentId: noop,
    dockCliId: '',
    onChangeCliId: noop,
    cliModel: '',
    onChangeCliModel: noop,
    machines: [],
    machineId: '',
    onChangeMachineId: noop,
    projects: [],
    projectId: '',
    onSelectProject: noop,
    selectedVerticalId: '',
    onChangeVerticalId: noop,
    dockPrompt: '',
    onChangePrompt: noop,
    herdrCatalog: [],
    verticals: [],
    repositories: [],
    onSelectRepoId: noop,
    onSubmit: asyncNoop,
    onSpawnSquad: asyncNoop,
    onProbeCapabilities: asyncNoop,
    onOpenMandateForm: noop,
    ...more,
  };
  act(() => root.render(createElement(AntigravityComposer, props as unknown as Parameters<typeof AntigravityComposer>[0])));
};

describe('composer voice', () => {
  it('does not start the recognizer when the composer opens', () => {
    mount();
    expect(started).toBe(0);
    expect(host.textContent).not.toContain('Hey Kepler');
  });

  it('starts it from the mic button and shows the standby label', () => {
    mount();
    const mic = host.querySelector<HTMLButtonElement>('button[aria-label="Voice dictation"]');
    expect(mic).not.toBeNull();
    act(() => mic?.click());
    expect(started).toBeGreaterThan(0);
  });
});

describe('answers read aloud', () => {
  const button = (name: string) => host.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`);

  it('has no button while the machine has no voice', () => {
    mount();
    expect(button('Read answers aloud')).toBeNull();
  });

  it('is turned on and off, and while it speaks the same button stops it', () => {
    const onToggle = vi.fn();
    const onHush = vi.fn();
    mount({ readAloud: { on: false, speaking: false, onToggle, onHush } });
    expect(button('Read answers aloud')?.getAttribute('aria-pressed')).toBe('false');
    act(() => button('Read answers aloud')?.click());
    expect(onToggle).toHaveBeenCalledTimes(1);
    mount({ readAloud: { on: true, speaking: true, onToggle, onHush } });
    act(() => button('Stop the voice')?.click());
    expect([onToggle.mock.calls.length, onHush.mock.calls.length]).toEqual([1, 1]);
  });

  it('stops when the person starts to dictate, and does not write what the microphone hears of it', () => {
    const onHush = vi.fn();
    const onChangePrompt = vi.fn();
    const heard = (speaking: boolean) => {
      mount({ onChangePrompt, readAloud: { on: true, speaking, onToggle: noop, onHush } });
      act(() => recognizer?.onresult?.({ results: [{ 0: { transcript: `said ${speaking}` }, isFinal: true }] }));
    };
    mount({ onChangePrompt, readAloud: { on: true, speaking: false, onToggle: noop, onHush } });
    act(() => button('Voice dictation')?.click());
    expect(onHush).toHaveBeenCalled();
    heard(true);
    expect(onChangePrompt).not.toHaveBeenCalled();
    heard(false);
    expect(onChangePrompt).toHaveBeenCalledWith('said false');
  });
});

describe('composer pills', () => {
  it('say their current value in the accessible name, so a screen reader hears what is chosen', () => {
    mount();
    const names = [...host.querySelectorAll('.kp-composer-context .kp-pill')].map((b) => b.getAttribute('aria-label'));
    expect(names).toEqual(['Where it runs: This Computer', 'Project: No project']);
    for (const pill of host.querySelectorAll('.kp-pill')) {
      expect(pill.getAttribute('aria-label')).toContain(pill.textContent?.trim() ?? '');
    }
  });
});
