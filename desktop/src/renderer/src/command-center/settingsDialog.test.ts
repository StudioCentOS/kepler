// @vitest-environment jsdom
// The Settings dialog reached with Ctrl+, must mount in every tab and survive the states the
// server can return: no storage stats, no mandates, no catalog.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SettingsDialog } from './components/SettingsDialog';
import { SettingsHubView, type SettingsHubTab } from './views/SettingsHubView';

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

const bareRuntime = {
  mandates: undefined,
  daemonState: null,
  realtimeConnected: false,
  storageStats: null,
  canGovern: false,
  canManage: false,
  canApprove: false,
  busy: false,
  herdrCatalog: [],
  herdrMachines: [],
  herdrSessions: [],
  herdrAgents: [],
  readiness: null,
  signals: [],
  workflows: [],
  verticalCliBindings: {},
  governorSkills: [],
  governorCapabilities: [],
  storeMcpServers: [],
  storePlugins: [],
  repoStudyReports: [],
};

const base = {
  onTabChange: () => {},
  onClose: () => {},
  desktop: true,
  organizationName: 'AutCir',
  currentUser: { id: 'u1', name: 'Alex', email: 'c@example.com', role: 'owner' },
  themeId: 'kepler-dark',
  onSelectTheme: () => {},
  projects: [], repositories: [], verticals: [], documents: [], memoryEntries: [],
  modelRoutes: [], members: [], integrations: [], policies: [], budgets: [], auditLogs: [],
  runtime: bareRuntime,
  onLogout: () => {},
  onRefresh: async () => {},
  onToast: () => {},
};

const tabs: SettingsHubTab[] = ['appearance', 'models', 'governance', 'runtime'];

function renderInDialog(tab: SettingsHubTab): void {
  root.render(
    createElement(SettingsDialog, {
      open: true,
      hideCloseButton: true,
      onClose: () => {},
      children: createElement(SettingsHubView, { ...base, variant: 'dialog', activeTab: tab } as never),
    } as never),
  );
}

describe('settings dialog', () => {
  for (const tab of tabs) {
    it(`mounts the ${tab} tab as a dialog with a bare server state`, () => {
      expect(() => act(() => renderInDialog(tab))).not.toThrow();
      expect(container.querySelector('.kp-settings-dialog')).not.toBeNull();
    });
  }
});
