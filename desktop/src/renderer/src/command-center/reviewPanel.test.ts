// @vitest-environment jsdom
// The right panel shows who is working; a review only offers documents that have something in them.
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeAll, expect, it, vi } from 'vitest';
import { KeplerRightSidebar } from './components/KeplerRightSidebar';
import { AgentManagerInspector } from './views/AgentManagerInspector';

vi.mock('./useTeamSwarm', () => ({ useTeamSwarm: () => null }));

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

const nothing = (): void => undefined;

const panel = (open: boolean, workflowsOpened: boolean) =>
  createElement(KeplerRightSidebar, {
    open,
    width: 400,
    activeTab: 'inspector',
    centerMode: 'automations',
    browserOpen: false,
    workflowsOpened,
    context: {} as never,
    projects: [],
    agentRows: [],
    selectedVerticalId: '',
    inspectorContent: createElement('div', { id: 'review' }),
    browserContent: null,
    setWorkflowPropertiesHost: nothing,
    onClose: nothing,
    onOpenAgents: nothing,
    onOpenBoard: nothing,
  });

it('does not swap who is working for a review on the Automations screen', () => {
  const host = document.createElement('div');
  const root = createRoot(host);
  act(() => root.render(panel(false, false)));
  act(() => root.render(panel(true, false)));
  expect(host.querySelector('#review')).toBeNull();
  expect(host.textContent).toContain('Nobody is working');
  act(() => root.unmount());
});

it('says there is nothing to review instead of showing empty documents', () => {
  const host = document.createElement('div');
  const root = createRoot(host);
  const inspector = createElement(AgentManagerInspector, {
    widthPx: 400,
    busy: false,
    canManage: true,
    canApprove: true,
    activeWorkflow: null,
    activePlan: null,
    activeSession: null,
    herdrSessions: [],
    herdrCatalog: [],
    verticalCliBindings: {},
    comments: [],
    browserEvidenceRevision: 0,
    reviewDestination: null,
    onAddComment: async () => true,
    onSendCommentToAgent: async () => undefined,
    onRunStepOnHerdr: async () => undefined,
    onRouteActivePlan: async () => undefined,
    onAuthorizeWorkflow: async () => undefined,
    onCollectEvidence: async () => undefined,
  });
  act(() => root.render(inspector));
  expect(host.textContent).toContain('Nothing to review yet');
  expect(host.querySelector('[role="tab"]')).toBeNull();
  act(() => root.unmount());
});
