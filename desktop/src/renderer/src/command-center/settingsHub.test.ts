// @vitest-environment jsdom
// Mounting the Settings hub in every tab must not throw: a crash here takes the whole window down.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SettingsHubView, type SettingsHubTab } from './views/SettingsHubView';

// Stub what Settings itself reads.
vi.mock('../../shared/integrations', async (original) => ({
  ...(await original<typeof import('../../shared/integrations')>()),
  getIntegrationsSource: () => null,
  useAgentsFrom: () => [],
}));

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

const runtime = {
  mandates: [],
  daemonState: { enabled: true, processedIdempotencyKeysCount: 0 },
  realtimeConnected: true,
  storageStats: {
    storage: { engine: 'postgres', auditRows: 0, streamTurns: 0, dbPath: '/tmp/db' },
    llm: { geminiConfigured: false, configuredModelRoutes: 0 },
    realtime: { connectedClients: 0 },
    vaultKeyMode: 'ephemeral',
  },
  canGovern: true,
  busy: false,
  onDaemonControl: async () => {},
  onCrashRecovery: async () => {},
  onOpenMandates: () => {},
  readiness: [],
  signals: [],
  workflows: [],
  herdrCatalog: [],
  herdrRuntime: null,
  herdrMachines: [],
  herdrSessions: [],
  herdrAgents: [],
  activePtyCount: 0,
  verticalCliBindings: [],
  governorSkills: [],
  governorCapabilities: [],
  storeMcpServers: [],
  storePlugins: [],
  repoStudyReports: [],
  selectedPlanIdForRoute: null,
  setSelectedPlanIdForRoute: () => {},
  planRoutingPreview: null,
  gridVerticalId: null,
  setGridVerticalId: () => {},
  gridCliId: null,
  setGridCliId: () => {},
  gridPrompt: '',
  setGridPrompt: () => {},
  broadcastText: '',
  setBroadcastText: () => {},
  tileInputs: {},
  setTileInputs: () => {},
  onSpawnParallelSquad: async () => {},
  onSpawnCustomGridPane: async () => {},
  onBroadcastAllPanes: async () => {},
  onStopAllPanes: async () => {},
  onSendTilePrompt: async () => {},
  onStopSession: async () => {},
  onCollectEvidence: async () => {},
  onRoutePlanToHerdr: async () => {},
  onRegisterHerdrCli: async () => {},
  onFocusHerdrSession: () => {},
  onFocusGridSession: () => {},
  onAuthorizeWorkflow: async () => {},
  onOpenMissionItem: () => {},
  onRefreshMission: async () => {},
  onRefreshStore: async () => {},
  canManage: true,
  canApprove: true,
} as unknown as Parameters<typeof SettingsHubView>[0]['runtime'];

const user = { id: 'u1', name: 'Alex', email: 'c@example.com', role: 'owner' } as Parameters<typeof SettingsHubView>[0]['currentUser'];

const base = {
  onTabChange: () => {},
  desktop: true,
  organizationName: 'AutCir',
  currentUser: user,
  themeId: 'kepler-dark' as Parameters<typeof SettingsHubView>[0]['themeId'],
  onSelectTheme: () => {},
  projects: [],
  repositories: [],
  verticals: [],
  documents: [],
  memoryEntries: [],
  modelRoutes: [],
  members: [],
  integrations: [],
  policies: [],
  budgets: [],
  auditLogs: [],
  runtime,
  onLogout: () => {},
  onRefresh: async () => {},
  onToast: () => {},
};

const tabs: SettingsHubTab[] = ['appearance', 'models', 'governance', 'runtime'];

describe('settings hub', () => {
  for (const tab of tabs) {
    it(`mounts the ${tab} tab without throwing`, () => {
      expect(() => {
        act(() => root.render(createElement(SettingsHubView, { ...base, activeTab: tab } as never)));
      }).not.toThrow();
      expect(container.innerHTML.length).toBeGreaterThan(0);
    });
  }

  it('mounts the Runtime tab with no storage stats yet', () => {
    const bare = { ...runtime, storageStats: null } as unknown as typeof runtime;
    expect(() => {
      act(() => root.render(createElement(SettingsHubView, { ...base, runtime: bare, activeTab: 'runtime' } as never)));
    }).not.toThrow();
  });

  it('mounts the Runtime tab before the daemon state is loaded', () => {
    const loading = { ...runtime, daemonState: null } as unknown as typeof runtime;
    act(() => root.render(createElement(SettingsHubView, { ...base, runtime: loading, activeTab: 'runtime' } as never)));
    expect(container.textContent).toContain('Unknown');
    expect(container.textContent).toContain('not been loaded');
  });

  it('keeps the absolute database path out of the normal Runtime view', () => {
    act(() => root.render(createElement(SettingsHubView, { ...base, activeTab: 'runtime' } as never)));
    const visible = container.cloneNode(true) as HTMLElement;
    visible.querySelectorAll('details').forEach((node) => node.remove());
    expect(visible.textContent).not.toContain('/tmp/db');
    expect(container.querySelector('details')?.textContent).toContain('/tmp/db');
  });

  it('asks for the policies and the audit log only while Team & Governance is on screen', () => {
    const asked: boolean[] = [];
    const onGovernanceOpen = (open: boolean) => asked.push(open);
    act(() => root.render(createElement(SettingsHubView, { ...base, onGovernanceOpen, activeTab: 'runtime' } as never)));
    expect(asked).toEqual([]);
    act(() => root.render(createElement(SettingsHubView, { ...base, onGovernanceOpen, activeTab: 'governance' } as never)));
    expect(asked).toEqual([true]);
    act(() => root.render(createElement(SettingsHubView, { ...base, onGovernanceOpen, activeTab: 'runtime' } as never)));
    expect(asked).toEqual([true, false]);
  });

  it('gives a reason for a stream that is reconnecting', () => {
    const offline = { ...runtime, realtimeConnected: false } as unknown as typeof runtime;
    act(() => root.render(createElement(SettingsHubView, { ...base, runtime: offline, activeTab: 'runtime' } as never)));
    expect(container.textContent).toContain('Reconnecting');
    expect(container.textContent).toContain('has not reported a phase');
  });

  it('shows the phase, attempt and last error the stream client reports', () => {
    const offline = {
      ...runtime,
      realtimeConnected: false,
      realtime: { phase: 'backoff', attempt: 2, lastError: 'SSE HTTP 500' },
    } as unknown as typeof runtime;
    act(() => root.render(createElement(SettingsHubView, { ...base, runtime: offline, activeTab: 'runtime' } as never)));
    expect(container.textContent).toContain('Phase: backoff');
    expect(container.textContent).toContain('Attempt 2');
    expect(container.textContent).toContain('Last error: SSE HTTP 500');
  });

  it('offers Models & Keys when no route is configured', () => {
    const onTabChange = vi.fn();
    act(() => root.render(createElement(SettingsHubView, { ...base, onTabChange, activeTab: 'runtime' } as never)));
    const button = Array.from(container.querySelectorAll('button')).find((node) =>
      node.textContent?.includes('Open Models & Keys'),
    );
    expect(button).toBeTruthy();
    act(() => button?.click());
    expect(onTabChange).toHaveBeenCalledWith('models');
  });
});
