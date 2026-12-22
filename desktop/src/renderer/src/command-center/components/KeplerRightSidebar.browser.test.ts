// @vitest-environment jsdom
// Opening the embedded browser swaps the panel for the browser, and every hook of the panel must still
// run: skipping one makes React throw and the whole window goes black.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { KeplerRightSidebar, type KeplerRightSidebarProps } from './KeplerRightSidebar';

vi.mock('../apiClient', () => ({
  api: { getTeamSwarmState: vi.fn(async () => ({})) },
  streamBrainTurn: vi.fn(),
}));

let host: HTMLDivElement;
let root: Root;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});
beforeEach(() => {
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const props = (browserOpen: boolean): KeplerRightSidebarProps =>
  ({
    open: true,
    width: 360,
    activeTab: 'inspector',
    centerMode: 'chat',
    browserOpen,
    workflowsOpened: false,
    context: { currentProject: null, primaryRepo: null },
    projects: [],
    agentRows: [],
    selectedVerticalId: '',
    inspectorContent: null,
    browserContent: createElement('div', { id: 'the-browser' }, 'browser'),
    setWorkflowPropertiesHost: () => undefined,
    onClose: () => undefined,
    onOpenAgents: () => undefined,
    onOpenBoard: () => undefined,
  }) as unknown as KeplerRightSidebarProps;

describe('KeplerRightSidebar', () => {
  it('swaps to the browser and back without losing a hook', () => {
    act(() => root.render(createElement(KeplerRightSidebar, props(false))));
    act(() => root.render(createElement(KeplerRightSidebar, props(true))));
    expect(host.querySelector('#the-browser')).not.toBeNull();
    act(() => root.render(createElement(KeplerRightSidebar, props(false))));
    expect(host.querySelector('#the-browser')).toBeNull();
  });
});
