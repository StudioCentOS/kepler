// @vitest-environment jsdom
// Nothing of the Market is installed or removed by the first click: the page first says what starts or what is lost.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';

const api = vi.hoisted(() => ({
  searchOfficialMarketplace: vi.fn(),
  getRegistrySkills: vi.fn(async () => []),
  getAgentCatalog: vi.fn(async () => ({ agents: [] })),
  getOrganisationAgents: vi.fn(async () => ({ agents: [{ id: 'a1', name: 'QA', runtime: 'x', enabled: true, assigned_plugin_ids: ['p1'], assigned_mcp_server_ids: ['m1'] }] })),
  installStoreMcpServer: vi.fn(async () => ({})),
  installMarketplaceSkill: vi.fn(async () => ({ skill: { name: 'Review' }, fetchedLive: false })),
  installStorePlugin: vi.fn(async () => ({})),
  deleteStorePlugin: vi.fn(async () => ({ ok: true })),
  deleteStoreMcpServer: vi.fn(async () => ({ ok: true })),
  clearStorePluginSecret: vi.fn(async () => ({})),
}));
vi.mock('../apiClient', () => ({ api }));
vi.mock('../components/SkillsMarketplaceView', () => ({ SkillsMarketplaceView: () => null }));
vi.mock('../components/RepoStudyKnowledgeHub', () => ({ RepoStudyKnowledgeHub: () => null }));
vi.mock('./AgentsHubView', () => ({ AgentsHubView: () => null }));

import { CustomizationsView } from './CustomizationsView';

const listing = { publisher: 'acme', version: '1', description: 'd', source: 'mcp_market', category: 'code', liveFromRegistry: false };
const items = [
  { ...listing, id: 'i1', kind: 'mcp', slug: 'files', name: 'Files', transport: 'stdio', command: 'npx -y files-mcp' },
  { ...listing, id: 'i2', kind: 'skill', slug: 'review', name: 'Review' },
  { ...listing, id: 'i3', kind: 'plugin', slug: 'lens', name: 'Lens', capabilities: ['zoom'] },
];
const plugin = { id: 'p1', slug: 'mine', name: 'Mine', publisher: 'me', version: '1', description: 'd', category: 'code', capabilities: [], enabled: true, hasSecret: true, secretEnvVar: 'MINE_KEY', source: 'custom' };
const server = { id: 'm1', slug: 'db', name: 'Database', description: 'd', transport: 'stdio', command: 'npx db-mcp', tools: [], enabled: true };

let host: HTMLDivElement;
let root: Root;
const settle = (): Promise<void> => act(async () => { await new Promise((done) => setTimeout(done, 260)); });
const button = (label: string, scope: ParentNode = host): HTMLButtonElement => {
  const found = [...scope.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? b.textContent?.trim()) === label);
  if (!found) throw new Error(`no button ${label}`);
  return found;
};
const press = (element: HTMLElement): Promise<void> => act(async () => element.click());
const question = (): HTMLElement => host.querySelector<HTMLElement>('dialog.kp-install')!;

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement): void { this.open = true; };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement): void { this.open = false; this.dispatchEvent(new Event('close')); };
});
beforeEach(async () => {
  vi.clearAllMocks();
  api.searchOfficialMarketplace.mockResolvedValue({ items, liveRegistryReachable: true });
  host = document.createElement('div');
  document.body.append(host);
  root = createRoot(host);
  const none = async (): Promise<void> => undefined;
  const props = {
    subView: 'main', onChangeSubView: none, agentsTab: 'agents', onChangeAgentsTab: none, activeThemeId: 'mocha', onSelectTheme: none, projects: [], repositories: [],
    agents: [], runs: [], verticals: [], plans: [], tasks: [], memoryEntries: [], modelRoutes: [], integrations: [], currentUser: {}, onRefresh: none, onToast: none,
    runtime: { storePlugins: [plugin], storeMcpServers: [server], governorSkills: [], governorCapabilities: [], herdrAgents: [], canGovern: true, onRefreshStore: none, onRefreshMission: none },
  };
  await act(async () => root.render(createElement(CustomizationsView, props as unknown as Parameters<typeof CustomizationsView>[0])));
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const market = async (): Promise<void> => {
  await press(button('Marketplace'));
  await settle();
};
const body = (name: string): HTMLElement =>
  [...host.querySelectorAll<HTMLElement>('.kp-ag-cust-body')].find((b) => b.querySelector('.kp-ag-cust-name')?.textContent === name)!;

it.each([
  ['Files', 'npx -y files-mcp', () => api.installStoreMcpServer],
  ['Review', 'instructions that agents can load', () => api.installMarketplaceSkill],
  ['Lens', 'zoom', () => api.installStorePlugin],
] as const)('%s: the plus asks, Cancel installs nothing, Install installs once', async (name, says, call) => {
  await market();
  await press(button(`Install ${name}`));
  expect(call()).not.toHaveBeenCalled();
  expect(question().textContent).toContain(says);
  await press(button('Cancel', question()));
  expect(question()).toBeNull();
  expect(call()).not.toHaveBeenCalled();
  await press(button(`Install ${name}`));
  await press(button('Install', question()));
  expect(call()).toHaveBeenCalledTimes(1);
});

it.each([['Files', () => api.installStoreMcpServer], ['Review', () => api.installMarketplaceSkill]] as const)('a click on the name of %s installs nothing', async (name, call) => {
  await market();
  await press(body(name));
  expect(call()).not.toHaveBeenCalled();
  expect(question().textContent).toContain(`Install ${name}?`);
});

it('removes a plugin only after naming the secret and the agents that lose it', async () => {
  await press(body('Mine'));
  await press(button('Remove'));
  expect(api.deleteStorePlugin).not.toHaveBeenCalled();
  expect(question().textContent).toContain('MINE_KEY');
  expect(question().textContent).toContain('These agents lose it: QA');
  await press(button('Remove', question()));
  expect(api.deleteStorePlugin).toHaveBeenCalledWith('p1');
});

it('uninstalls a server only after naming its command and the agents that lose it', async () => {
  await press(button('Actions for Database'));
  await press(button('Uninstall'));
  expect(api.deleteStoreMcpServer).not.toHaveBeenCalled();
  expect(question().textContent).toContain('npx db-mcp');
  expect(question().textContent).toContain('QA');
  await press(button('Uninstall', question()));
  expect(api.deleteStoreMcpServer).toHaveBeenCalledWith('m1');
});

it('clears a saved secret only after saying that it cannot be shown first', async () => {
  await press(body('Mine'));
  await press(button('Configure'));
  await press(button('Clear secret'));
  expect(api.clearStorePluginSecret).not.toHaveBeenCalled();
  expect(question().textContent).toContain('The saved secret MINE_KEY is deleted');
  await press(button('Cancel', question()));
  expect(api.clearStorePluginSecret).not.toHaveBeenCalled();
  await press(button('Clear secret'));
  await press(button('Clear', question()));
  expect(api.clearStorePluginSecret).toHaveBeenCalledWith('p1');
});

it('opens every row with the keyboard and has no button that can never be pressed', async () => {
  api.searchOfficialMarketplace.mockResolvedValue({ items: [...items, { ...listing, id: 'i4', kind: 'mcp', slug: 'db', name: 'Database', transport: 'stdio' }], liveRegistryReachable: true });
  await market();
  for (const name of ['Files', 'Review', 'Lens']) expect(body(name).tagName).toBe('BUTTON');
  expect(body('Database').parentElement!.textContent).toContain('Installed');
  expect(host.querySelectorAll('.kp-ag-cust-item button:disabled')).toHaveLength(0);
  // One that is installed has nothing to press but its text, which opens what it is.
  expect([...body('Database').parentElement!.querySelectorAll('button')]).toEqual([body('Database')]);
  await act(async () => body('Database').click());
  expect(document.querySelector('dialog[open]')!.textContent).toContain('Installed in this workspace');
});

it('does not list what the last search found under other words', async () => {
  await market();
  expect(body('Files')).toBeDefined();
  api.searchOfficialMarketplace.mockReturnValue(new Promise(() => undefined));
  const input = host.querySelector<HTMLInputElement>('.kp-ag-cust-search input')!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, 'zzz');
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(body('Files')).toBeUndefined();
});
