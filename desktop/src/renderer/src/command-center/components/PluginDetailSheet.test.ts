// @vitest-environment jsdom
// The plugin detail is the one place that answers "what is this, what does it need, what can I do".
// These render the real sheet for a catalog item, a configured-ready plugin and a native one.
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CuratedPluginCatalogItem, InstalledPlugin } from '../../../../shared/storeCatalog';
import { PluginDetailSheet, type PluginDetailSheetProps } from './PluginDetailSheet';

const curated: CuratedPluginCatalogItem = {
  slug: 'cloudflare',
  name: 'Cloudflare Workers & Data Platform',
  publisher: 'cloudflare',
  version: '1.4.2',
  description: 'Build, deploy and manage applications across Workers, D1, R2, KV and Pages.',
  category: 'cloud',
  setupRequired: true,
  companionMcpSlug: 'cloudflare-mcp',
  secretEnvVar: 'CLOUDFLARE_API_TOKEN',
  setupHint: 'Create an API token with Workers and D1 permissions.',
  capabilities: ['workers', 'd1', 'r2'],
};

const installed = (overrides: Partial<InstalledPlugin> = {}): InstalledPlugin => ({
  id: 'plg-stripe',
  slug: 'stripe',
  name: 'Stripe Payments',
  publisher: 'stripe',
  version: '1.2.0',
  description: 'Accept payments and reconcile subscriptions from the workspace.',
  category: 'api',
  setupRequired: true,
  secretEnvVar: 'STRIPE_SECRET_KEY',
  companionMcpSlug: 'stripe-mcp',
  capabilities: ['payments', 'subscriptions'],
  enabled: true,
  hasSecret: false,
  configured: false,
  source: 'curated',
  installedAt: '2026-12-01T00:00:00.000Z',
  updatedAt: '2026-12-01T00:00:00.000Z',
  ...overrides,
});

const checkProject = vi.hoisted(() => vi.fn());
vi.mock('../apiClient', () => ({ api: { checkProject } }));

let host: HTMLDivElement;
let root: Root;

const settle = async (): Promise<void> => {
  await act(async () => {
    await Promise.resolve();
  });
};

const props = (overrides: Partial<PluginDetailSheetProps> = {}): PluginDetailSheetProps => ({
  installed: null,
  curated: null,
  installedMcpSlugs: new Set<string>(),
  canGovern: true,
  busy: false,
  error: null,
  projects: [],
  onClose: vi.fn(),
  onInstall: vi.fn(),
  onToggle: vi.fn(),
  onRemove: vi.fn(),
  onSaveConfig: vi.fn(async () => true),
  onClearSecret: vi.fn(),
  ...overrides,
});

const render = async (overrides: Partial<PluginDetailSheetProps> = {}): Promise<void> => {
  act(() => root.render(createElement(PluginDetailSheet, props(overrides))));
  await settle();
};

const button = (label: string): HTMLButtonElement | undefined =>
  [...host.querySelectorAll('button')].find((element) => element.textContent?.trim() === label);

const type = (input: HTMLInputElement, value: string): void => {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
  setter?.call(input, value);
  input.dispatchEvent(new Event('input', { bubbles: true }));
};

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  // jsdom has no dialog implementation; a modal that records `open` is enough for these assertions.
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement): void {
    this.setAttribute('open', '');
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement): void {
    this.removeAttribute('open');
    this.dispatchEvent(new Event('close'));
  };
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

describe('a plugin that reads the files of a project', () => {
  const projects = [{ id: 'p1', name: 'Shop' }] as unknown as PluginDetailSheetProps['projects'];
  const docker = (enabled: boolean) => installed({ slug: 'docker-compose-companion', setupRequired: false, enabled });

  it('checks the project that was chosen and shows the file and the line', async () => {
    checkProject.mockResolvedValue({ plugin: 'docker-compose-companion', files: ['Dockerfile'], total: 1, findings: [{ file: 'Dockerfile', line: 3, level: 'wrong', message: 'It is open.' }] });
    await render({ installed: docker(true), projects });
    act(() => button('Check')!.click());
    await settle();
    expect(checkProject).toHaveBeenCalledWith('p1', 'docker-compose-companion');
    expect(host.textContent).toContain('Read Dockerfile: 1 thing to look at.');
    expect(host.textContent).toContain('Dockerfile:3');
  });

  it('says what it looks for when the project has none, and has no button while it is off', async () => {
    checkProject.mockResolvedValue({ plugin: 'docker-compose-companion', files: [], total: 0, findings: [] });
    await render({ installed: docker(true), projects });
    act(() => button('Check')!.click());
    await settle();
    expect(host.textContent).toContain('the check looks for a Dockerfile or a compose file');
    await render({ installed: docker(false), projects });
    expect(button('Check')).toBeUndefined();
  });
});

describe('PluginDetailSheet', () => {
  it('shows a catalog item with its full name, requirements and an Install action', async () => {
    const install = vi.fn();
    await render({ curated, onInstall: install });

    expect(host.textContent).toContain('Cloudflare Workers & Data Platform');
    expect(host.textContent).toContain('Build, deploy and manage applications');
    expect(host.textContent).toContain('Credential CLOUDFLARE_API_TOKEN');
    expect(host.textContent).toContain('Companion MCP server cloudflare-mcp');
    expect(host.textContent).toContain('Available');
    expect(host.textContent).toContain('Not installed in this workspace yet.');

    act(() => button('Install')!.click());
    expect(install).toHaveBeenCalledTimes(1);
  });

  it('reports what blocks an installed plugin and saves a credential from the same sheet', async () => {
    const toggle = vi.fn();
    const save = vi.fn(async () => true);
    await render({ installed: installed(), installedMcpSlugs: new Set(['stripe-mcp']), onToggle: toggle, onSaveConfig: save });

    expect(host.textContent).toContain('Needs setup');
    // Each thing is said once: the name in the title, what is missing in its own line.
    for (const once of ['Stripe Payments', 'v1.2.0', 'STRIPE_SECRET_KEY']) expect(host.textContent!.split(once)).toHaveLength(2);
    expect(host.textContent).toContain('Not stored yet.');
    expect(host.textContent).toContain('Companion MCP server stripe-mcp');
    expect(host.textContent).toContain('Installed in this workspace.');

    act(() => button('Configure')!.click());
    const secret = host.querySelectorAll('input')[1] as HTMLInputElement;
    const endpoint = host.querySelectorAll('input')[0] as HTMLInputElement;
    act(() => {
      type(endpoint, 'https://api.stripe.com');
      type(secret, 'sk_test_value');
    });
    act(() => button('Save to vault')!.click());
    expect(save).toHaveBeenCalledWith({ endpointUrl: 'https://api.stripe.com', secret: 'sk_test_value' });

    act(() => button('Disable')!.click());
    expect(toggle).toHaveBeenCalledTimes(1);
  });

  it('calls a built-in plugin native and hides configuration it does not need', async () => {
    await render({
      installed: installed({
        slug: 'swarm',
        name: 'Swarm',
        builtIn: true,
        setupRequired: false,
        secretEnvVar: undefined,
        companionMcpSlug: undefined,
      }),
    });

    expect(host.textContent).toContain('Native');
    expect(host.textContent).toContain('Ships with Kepler as part of the base install.');
    expect(button('Configure')).toBeUndefined();
    expect(host.textContent).toContain('No credential or companion server is declared.');
  });
});
