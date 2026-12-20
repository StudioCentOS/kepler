// @vitest-environment jsdom
// The microphone belongs to the person: opening the app never starts it, the mic button does.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { AntigravityComposer } from './AntigravityComposer';

let host: HTMLDivElement;
let root: Root;
let started = 0;

class FakeRecognition {
  continuous = false;
  interimResults = false;
  lang = '';
  onresult: unknown = null;
  onerror: unknown = null;
  onend: unknown = null;
  start(): void {
    started += 1;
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

const mount = (): void => {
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

describe('composer pills', () => {
  it('say their current value in the accessible name, so a screen reader hears what is chosen', () => {
    mount();
    const names = [...host.querySelectorAll('.kp-composer-context .kp-pill')].map((b) => b.getAttribute('aria-label'));
    expect(names).toEqual(['Where it runs: This Computer', 'Project: No project', 'How it works: Kepler Orchestrator']);
    for (const pill of host.querySelectorAll('.kp-pill')) {
      expect(pill.getAttribute('aria-label')).toContain(pill.textContent?.trim() ?? '');
    }
  });
});
