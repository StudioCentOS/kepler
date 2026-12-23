// What an install brings onto this machine and what a removal takes away, read from the item itself. Nothing is inferred beyond it.
import { CURATED_MCP_CATALOG, CURATED_PLUGIN_CATALOG, type InstalledMcpServer, type InstalledPlugin, type KeplerJsonHook, type LiveMarketplaceItem } from '../../../shared/storeCatalog';

export interface InstallSummary {
  name: string;
  kind: 'skill' | 'MCP server' | 'plugin' | 'agent';
  publisher: string;
  source: string;
  /** False for public registries: the dialog says so before anything runs. */
  reviewed: boolean;
  can: string[];
}

export function skillSummary(item: { name: string; requiredCapabilities: string[] }): InstallSummary {
  return {
    name: item.name,
    kind: 'skill',
    publisher: 'Kepler',
    source: 'Bundled with this app',
    reviewed: true,
    can: [
      'Add written instructions that agents can load. It is marked approved on install.',
      ...(item.requiredCapabilities.length > 0 ? [`Asks for: ${item.requiredCapabilities.join(', ')}`] : []),
    ],
  };
}

function connection(endpoint: string | undefined, command: string | undefined): string {
  if (endpoint) return `Connect to ${endpoint}. What the agent sends to its tools goes to that address.`;
  if (command) return `Run this program on your machine: ${command}`;
  return 'No address or command is declared.';
}

export function curatedMcpSummary(item: {
  name: string;
  transport: 'http' | 'stdio';
  defaultEndpointUrl?: string;
  defaultCommand?: string;
  tools: string[];
  secretEnvVar?: string;
}): InstallSummary {
  return {
    name: item.name,
    kind: 'MCP server',
    publisher: 'Listed in the Kepler catalog',
    source: 'Built-in catalog',
    reviewed: true,
    can: [
      connection(item.transport === 'http' ? item.defaultEndpointUrl : undefined, item.defaultCommand),
      ...(item.tools.length > 0 ? [`Offer these tools: ${item.tools.join(', ')}`] : []),
      ...(item.secretEnvVar ? [`Needs a secret you provide later: ${item.secretEnvVar}`] : []),
    ],
  };
}

export function registryMcpSummary(entry: { name: string; version: string; source?: string; remote?: string }): InstallSummary {
  const url = entry.remote ?? entry.source;
  const endpoint = url?.startsWith('https://') ? url : undefined;
  return {
    name: entry.name,
    kind: 'MCP server',
    publisher: entry.name.includes('/') ? entry.name.split('/')[0]! : 'Unknown',
    source: `Public MCP registry, version ${entry.version || 'unknown'}`,
    reviewed: false,
    can: [connection(endpoint, endpoint ? undefined : `npx -y ${entry.name}`)],
  };
}

export function curatedPluginSummary(item: {
  name: string;
  publisher: string;
  version: string;
  secretEnvVar?: string;
  setupHint?: string;
  companionMcpSlug?: string;
  capabilities?: string[];
}): InstallSummary {
  return {
    name: item.name,
    kind: 'plugin',
    publisher: item.publisher,
    source: `Built-in catalog, version ${item.version}`,
    reviewed: true,
    can: [
      ...pluginBrings(item.companionMcpSlug, item.capabilities),
      ...(item.secretEnvVar ? [`Needs a secret you provide later: ${item.secretEnvVar}`] : []),
      ...(item.setupHint ? [item.setupHint] : []),
    ],
  };
}

export function extensionSummary(ext: { namespace: string; name: string; title: string; version: string }): InstallSummary {
  return {
    name: ext.title || ext.name,
    kind: 'plugin',
    publisher: ext.namespace,
    source: `Open VSX, version ${ext.version || 'unknown'}`,
    reviewed: false,
    can: ['Register this editor extension in the workspace.'],
  };
}

/** What a listing of the Market brings: the same fields the install sends, so the two cannot disagree. */
export function marketSummary(item: LiveMarketplaceItem): InstallSummary {
  const base = {
    name: item.name,
    publisher: item.publisher,
    // The built-in catalogue writes the kind of the item where a version would be.
    source: `${item.liveFromRegistry ? 'Public registry' : 'Built-in catalog'}${/\d/.test(item.version) ? `, version ${item.version}` : ''}`,
    reviewed: !item.liveFromRegistry,
  };
  const secret = item.secretEnvVar ? [`Needs a secret you provide later: ${item.secretEnvVar}`] : [];
  if (item.kind === 'mcp') {
    const http = (item.transport || (item.endpointUrl ? 'http' : 'stdio')) === 'http';
    return {
      ...base,
      kind: 'MCP server',
      can: [
        connection(http ? item.endpointUrl : undefined, http ? undefined : item.command),
        STARTS_LATER,
        ...(item.tools?.length ? [`Offer these tools: ${item.tools.join(', ')}`] : []),
        ...secret,
      ],
    };
  }
  if (item.kind === 'skill') {
    return {
      ...base,
      kind: 'skill',
      can: [
        'Add written instructions that agents can load. It is marked approved on install.',
        ...(item.rawSkillUrl ? [`Download the text as it is now from ${item.rawSkillUrl}`] : []),
      ],
    };
  }
  return { ...base, kind: 'plugin', can: [...pluginBrings(item.companionMcpSlug, item.capabilities), ...secret] };
}

const STARTS_LATER = 'Installing starts nothing. It starts with each agent you give it to, with the permissions of your account.';

function pluginBrings(companionSlug: string | undefined, capabilities: string[] | undefined): string[] {
  const server = CURATED_MCP_CATALOG.find((entry) => entry.slug === companionSlug);
  return [
    ...(server ? [`Add the MCP server ${server.name}. ${connection(server.transport === 'http' ? server.defaultEndpointUrl : undefined, server.defaultCommand)}`, STARTS_LATER] : []),
    capabilities?.length ? `Add to this workspace: ${capabilities.join(', ')}` : 'Add its features to this workspace.',
  ];
}

/** What the chat would install by this name, from Kepler's own catalogue: one line the owner reads before confirming. */
export function installLine(name: string): string {
  const same = (entry: { name: string }): boolean => entry.name.trim().toLowerCase() === name.trim().toLowerCase();
  const server = CURATED_MCP_CATALOG.find(same);
  if (server) return connection(server.transport === 'http' ? server.defaultEndpointUrl : undefined, server.defaultCommand);
  const plugin = CURATED_PLUGIN_CATALOG.find(same);
  if (plugin) return pluginBrings(plugin.companionMcpSlug, plugin.capabilities).filter((line) => line !== STARTS_LATER).join('. ');
  return 'Add written instructions that agents can load, approved on install.';
}

export function agentSummary(agent: { name: string; description: string }): InstallSummary {
  return {
    name: agent.name,
    kind: 'agent',
    publisher: 'Found on this machine',
    source: 'The agent files of this computer',
    reviewed: true,
    can: ['Add its instructions to this workspace, so it can join a project team.', 'Installing starts nothing.'],
  };
}

/** What a removal takes away for good. */
export interface RemovalSummary {
  verb: 'Remove' | 'Uninstall' | 'Disconnect' | 'Delete';
  name: string;
  lost: string[];
}

/** The agents that have it, by name. Null when they could not be read: the question says so instead of guessing. */
export type Users = readonly string[] | null;

function users(names: Users): string[] {
  if (!names) return ['Kepler could not read which agents have it.'];
  if (names.length === 0) return ['No agent has it, so no agent loses anything.'];
  return [`These agents lose it: ${names.join(', ')}. Installing it again does not give it back to them.`];
}

const secretLost = (has: boolean | undefined, name: string | undefined): string[] =>
  has ? [`The saved secret${name ? ` ${name}` : ''} is deleted. Kepler cannot show it to you first.`] : [];

export function serverRemoval(server: InstalledMcpServer, plugins: readonly InstalledPlugin[], agents: Users): RemovalSummary {
  // A plugin starts its server from the catalogue when nobody installed it: removing the server does not stop it.
  const through = plugins.filter((plugin) => plugin.enabled && plugin.companionMcpSlug === server.slug);
  const goesOn = through.filter((plugin) => !plugin.setupRequired || plugin.hasSecret);
  const stops = through.filter((plugin) => !goesOn.includes(plugin));
  const names = (list: readonly InstalledPlugin[]): string => list.map((plugin) => plugin.name).join(', ');
  const address = server.transport === 'http' ? server.endpointUrl : server.command;
  return {
    verb: 'Uninstall',
    name: server.name,
    lost: [
      ...(address ? [`Kepler forgets ${server.transport === 'http' ? 'its address' : 'its command'}: ${address}`] : []),
      ...secretLost(server.hasSecret, server.secretEnvVar),
      ...users(agents),
      ...(goesOn.length ? [`It still starts, with its catalogue settings, for agents that have ${names(goesOn)}. Disable that plugin to stop it.`] : []),
      ...(stops.length ? [`${names(stops)} works through it and stops working.`] : []),
    ],
  };
}

export function pluginRemoval(plugin: InstalledPlugin, servers: readonly InstalledMcpServer[], agents: Users): RemovalSummary {
  const companion = servers.find((server) => server.slug === plugin.companionMcpSlug);
  return {
    verb: 'Remove',
    name: plugin.name,
    lost: [
      ...(plugin.hasSecret ? secretLost(true, plugin.secretEnvVar) : ['No secret is saved with it.']),
      ...(plugin.endpointUrl ? [`Kepler forgets its address: ${plugin.endpointUrl}`] : []),
      ...(plugin.source === 'custom' ? ['It was written by hand in this workspace: its description and capabilities are deleted, and the Market does not have them.'] : []),
      ...users(agents),
      ...(companion ? [`The MCP server ${companion.name} stays installed. Uninstall it by itself.`] : []),
      ...(plugin.slug.endsWith('-skills-pack') ? ['The skills it brought stay installed.'] : []),
    ],
  };
}

export function agentRemoval(name: string, inCatalog: boolean): RemovalSummary {
  return {
    verb: 'Uninstall',
    name,
    lost: [
      inCatalog ? 'Its instructions are deleted here. The file on this computer stays, so it can be installed again.' : 'Its instructions are deleted, and there is no other copy of them.',
      'It leaves every team it is on, and the copies made for projects are deleted with it.',
    ],
  };
}

export function hookRemoval(hook: KeplerJsonHook): RemovalSummary {
  return { verb: 'Delete', name: hook.name, lost: [`The hook on ${hook.event} (${hook.matcher}) stops, and its settings are deleted.`] };
}

export function integrationRemoval(item: { id: string; name: string; hasSecret?: boolean; endpointUrl?: string }): RemovalSummary {
  return {
    verb: 'Disconnect',
    name: item.name,
    lost: [
      ...secretLost(item.hasSecret, undefined),
      // The server keeps the address of GitHub and clears the others.
      ...(item.endpointUrl && item.id !== 'github' ? [`Kepler forgets its address: ${item.endpointUrl}`] : []),
      'What uses it stops working until you connect it again.',
    ],
  };
}
