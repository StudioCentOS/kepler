import { describe, expect, it } from 'vitest';
import { CURATED_OFFICIAL_SKILLS_CATALOG, type InstalledMcpServer, type InstalledPlugin, type LiveMarketplaceItem } from '../../../shared/storeCatalog';
import { agentRemoval, curatedMcpSummary, extensionSummary, installLine, marketSummary, pluginRemoval, registryMcpSummary, serverRemoval, skillSummary, startsWith } from './installSummary';

describe('install summaries', () => {
  it('says a registry server without an https address runs a downloaded program', () => {
    const summary = registryMcpSummary({ name: 'acme/files', version: '2.0.0', source: 'git+ssh://example' });
    expect(summary.reviewed).toBe(false);
    expect(summary.publisher).toBe('acme');
    expect(summary.can).toEqual(['Run this program on your machine: npx -y acme/files']);
  });

  it('says where a remote server sends data', () => {
    const summary = registryMcpSummary({ name: 'files', version: '', remote: 'https://mcp.example.com' });
    expect(summary.publisher).toBe('Unknown');
    expect(summary.can[0]).toContain('https://mcp.example.com');
  });

  it('lists tools and the secret of a catalog server', () => {
    const summary = curatedMcpSummary({ name: 'Git', transport: 'stdio', defaultCommand: 'git-mcp', tools: ['log'], secretEnvVar: 'GIT_TOKEN_NAME' });
    expect(summary.can).toEqual(['Run this program on your machine: git-mcp', 'Offer these tools: log', 'Needs a secret you provide later: GIT_TOKEN_NAME']);
  });

  it('keeps unreviewed sources marked', () => {
    expect(extensionSummary({ namespace: 'ms', name: 'python', title: '', version: '1' }).reviewed).toBe(false);
    expect(skillSummary({ name: 'S', requiredCapabilities: [] }).can).toHaveLength(1);
  });
});

describe('what a listing of the Market brings', () => {
  const item = (more: Partial<LiveMarketplaceItem>): LiveMarketplaceItem =>
    ({ id: 'x', slug: 'x', name: 'X', publisher: 'acme', version: '1', description: '', source: 'mcp_market', category: 'code', liveFromRegistry: false, kind: 'mcp', ...more });

  it('names the program, and the address when there is no program', () => {
    expect(marketSummary(item({ transport: 'stdio', command: 'npx -y files' })).can[0]).toBe('Run this program on your machine: npx -y files');
    expect(marketSummary(item({ endpointUrl: 'https://mcp.example.com', command: 'ignored' })).can[0]).toContain('https://mcp.example.com');
  });

  it('names the program that comes with a plugin, and marks what nobody reviewed', () => {
    const plugin = marketSummary(item({ kind: 'plugin', companionMcpSlug: 'chrome-devtools-mcp', liveFromRegistry: true }));
    expect(plugin.can[0]).toContain('npx -y chrome-devtools-mcp@latest');
    expect(plugin.reviewed).toBe(false);
  });

  it('gives a version only when the listing has one', () => {
    expect(marketSummary(item({ version: 'SKILL.md' })).source).toBe('Built-in catalog');
    expect(marketSummary(item({ version: '1.2.0', liveFromRegistry: true })).source).toBe('Public registry, version 1.2.0');
  });

  it('says where the text of a skill is downloaded from', () => {
    expect(marketSummary(item({ kind: 'skill', rawSkillUrl: 'https://example.com/SKILL.md' })).can[1]).toContain('https://example.com/SKILL.md');
  });

  it('says that nobody read the text a catalogue skill downloads, and whose repository it is', () => {
    const skill = marketSummary(item({ kind: 'skill', publisher: 'anthropic', rawSkillUrl: 'https://example.com/SKILL.md' }));
    expect(skill.reviewed).toBe(false);
    expect(skill.can.join()).toContain('the public repository of anthropic. Kepler has not read this version');
    expect(marketSummary(item({ kind: 'skill' })).reviewed).toBe(true);
  });

  it('gives the chat the same words', () => {
    expect(installLine('chrome devtools mcp')).toContain('npx -y chrome-devtools-mcp@latest');
    const downloaded = CURATED_OFFICIAL_SKILLS_CATALOG.find((skill) => skill.rawUrl)!;
    expect(installLine(downloaded.name)).toContain(`Download the text as it is now from ${downloaded.rawUrl}`);
    expect(installLine('Swarm Coordinator & Message Board')).not.toContain('Download');
  });

  it('says at once that a name is not in the catalogue', () => {
    expect(installLine('No Such Thing')).toContain('cannot install it');
    expect(installLine('No Such Thing')).not.toContain('Add written instructions');
  });

  it('names what starts with an agent: a server, and the one behind a plugin, never a skill', () => {
    const mine = { slug: 'db', name: 'Database', transport: 'stdio', command: 'npx db-mcp' } as InstalledMcpServer;
    const lens = { slug: 'lens', name: 'Lens', companionMcpSlug: 'db' } as InstalledPlugin;
    expect(startsWith(['database', 'Lens', 'PR Review'], [mine], [lens])).toEqual(['database: Run this program on your machine: npx db-mcp', 'Lens: Run this program on your machine: npx db-mcp']);
    expect(startsWith(['Chrome DevTools MCP'], [], [])[0]).toContain('npx -y chrome-devtools-mcp@latest');
  });
});

describe('what a removal takes away', () => {
  const server = { id: 'm1', slug: 'chrome', name: 'Chrome', transport: 'stdio', command: 'npx chrome', hasSecret: true, secretEnvVar: 'KEY_NAME' } as InstalledMcpServer;
  const plugin = { id: 'p1', slug: 'browser', name: 'Browser', enabled: true, companionMcpSlug: 'chrome', source: 'curated' } as InstalledPlugin;

  it('names the secret and the agents that lose a server', () => {
    const { lost } = serverRemoval(server, [], ['Backend', 'QA']);
    expect(lost).toEqual([
      'Kepler forgets its command: npx chrome',
      'The saved secret KEY_NAME is deleted. Kepler cannot show it to you first.',
      'These agents lose it: Backend, QA. Installing it again does not give it back to them.',
    ]);
  });

  it('says that a plugin goes on starting the server, unless the plugin waits for its own key', () => {
    expect(serverRemoval(server, [plugin], []).lost.join()).toContain('It still starts');
    expect(serverRemoval(server, [{ ...plugin, setupRequired: true }], []).lost.join()).toContain('Browser works through it and stops working');
    expect(serverRemoval(server, [{ ...plugin, enabled: false }], []).lost.join()).not.toContain('Browser');
  });

  it('does not guess when the agents could not be read, and says which server stays', () => {
    const { lost } = pluginRemoval(plugin, [server], null);
    expect(lost).toContain('Kepler could not read which agents have it.');
    expect(lost).toContain('The MCP server Chrome stays installed. Uninstall it by itself.');
  });

  it('does not say that a server which is off goes on: it starts again', () => {
    const lost = serverRemoval({ ...server, enabled: false }, [plugin], []).lost.join();
    expect(lost).toContain('It is off now, and it will start again');
    expect(lost).not.toContain('still starts');
  });

  it('says what leaves with Cloud and Browser, and what stays saved', () => {
    const own = (slug: string): string => pluginRemoval({ ...plugin, slug, companionMcpSlug: undefined }, [], []).lost.join(' ');
    expect(own('kepler-cloud')).toContain('The Cloud page leaves the sidebar');
    expect(own('kepler-cloud')).toContain('go on costing');
    expect(own('kepler-browser')).toContain('cookies you gave it stay saved');
    expect(own('kepler-browser')).not.toContain('no agent loses anything');
  });

  it('does not promise the file, or the copies, of an agent it knows only by name', () => {
    expect(agentRemoval('QA', true).lost.join()).toContain('can be installed again');
    const unknown = agentRemoval('QA').lost.join();
    expect(unknown).not.toContain('file on this computer');
    expect(unknown).toContain('The copies made of it for projects stay');
  });
});
