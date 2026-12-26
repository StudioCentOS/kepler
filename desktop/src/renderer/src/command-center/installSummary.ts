// What an install brings onto this machine and what a removal takes away, read from the item itself. Nothing is inferred beyond it.
import { CURATED_MCP_CATALOG, CURATED_OFFICIAL_SKILLS_CATALOG, CURATED_PLUGIN_CATALOG, type InstalledMcpServer, type InstalledPlugin, type KeplerJsonHook, type LiveMarketplaceItem } from '../../../shared/storeCatalog';

export interface InstallSummary {
  name: string;
  kind: 'skill' | 'MCP server' | 'plugin' | 'agent';
  publisher: string;
  source: string;
  /** False for public registries: the dialog says so before anything runs. */
  reviewed: boolean;
  can: string[];
}

const INSTRUCTIONS = 'Add written instructions that agents can load. It is marked approved on install.';
const skillText = (publisher: string, url: string | undefined): string[] =>
  url ? [`Download the text as it is now from ${url}`, `That is the public repository of ${publisher}. Kepler has not read this version of the text.`] : [];

export function skillSummary(item: { name: string; requiredCapabilities: string[] }): InstallSummary {
  return {
    name: item.name,
    kind: 'skill',
    publisher: 'Kepler',
    source: 'Bundled with this app',
    reviewed: true,
    can: [
      INSTRUCTIONS,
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
      reviewed: base.reviewed && !item.rawSkillUrl,
      can: [INSTRUCTIONS, ...skillText(item.publisher, item.rawSkillUrl)],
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
  const skill = CURATED_OFFICIAL_SKILLS_CATALOG.find(same);
  if (skill) return [INSTRUCTIONS, ...skillText(skill.publisher, skill.rawUrl)].join(' ');
  return "It is not in Kepler's own catalogue, so this cannot install it. Choose it in the Market.";
}

/** What starts with an agent that is given these, by name: the servers, and the ones that plugins work through. Skills start nothing. */
export function startsWith(names: readonly string[], servers: readonly InstalledMcpServer[], plugins: readonly InstalledPlugin[]): string[] {
  return names.flatMap((name) => {
    const same = (entry: { name: string }): boolean => entry.name.trim().toLowerCase() === name.trim().toLowerCase();
    const plugin = plugins.find(same) ?? CURATED_PLUGIN_CATALOG.find(same);
    const slug = plugin?.companionMcpSlug;
    const mine = plugin ? servers.find((entry) => entry.slug === slug) : servers.find(same);
    if (mine) return [`${name}: ${connection(mine.transport === 'http' ? mine.endpointUrl : undefined, mine.command)}`];
    const listed = CURATED_MCP_CATALOG.find((entry) => (plugin ? entry.slug === slug : same(entry)));
    return listed ? [`${name}: ${connection(listed.transport === 'http' ? listed.defaultEndpointUrl : undefined, listed.defaultCommand)}`] : [];
  });
}

/** A removal that needs no reading of the item: the words are at the door that asks. */
export const removal = (verb: RemovalSummary['verb'], name: string, ...lost: string[]): RemovalSummary => ({ verb, name, lost });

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
  verb: 'Rewind' | 'Remove' | 'Uninstall' | 'Disconnect' | 'Delete' | 'Clear' | 'Revoke' | 'Forget' | 'Stop' | 'End' | 'Restart';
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
  const off = server.enabled === false;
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
      ...(goesOn.length ? [`${off ? 'It is off now, and it will start again' : 'It still starts'}, with its catalogue settings, for agents that have ${names(goesOn)}. Disable that plugin to ${off ? 'keep it off' : 'stop it'}.`] : []),
      ...(stops.length ? [`${names(stops)} works through it and stops working.`] : []),
    ],
  };
}

/** A part of Kepler that answers only while its plugin is installed (crates/control-plane/src/plugins.rs). */
const OWN_PLUGINS: Record<string, string> = {
  'kepler-cloud': 'The Cloud page leaves the sidebar, and Kepler stops reading and changing your machines. The machines stay on and go on costing. The keys you gave Kepler stay saved.',
  'kepler-browser': 'The Browser page leaves the sidebar, and no agent can open a site with it. The sites you chose and the cookies you gave it stay saved in Kepler.',
};

export function pluginRemoval(plugin: InstalledPlugin, servers: readonly InstalledMcpServer[], agents: Users): RemovalSummary {
  const companion = servers.find((server) => server.slug === plugin.companionMcpSlug);
  const own = OWN_PLUGINS[plugin.slug];
  if (own) return { verb: 'Remove', name: plugin.name, lost: [own, ...(agents?.length === 0 ? [] : users(agents))] };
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

/** `inCatalog` is left out where the page does not know if a file of the agent is on this computer: there the copies made for projects are not deleted either. */
export function agentRemoval(name: string, inCatalog?: boolean): RemovalSummary {
  const known = inCatalog !== undefined;
  return {
    verb: known ? 'Uninstall' : 'Delete',
    name,
    lost: [
      inCatalog ? 'Its instructions are deleted here. The file on this computer stays, so it can be installed again.' : known ? 'Its instructions are deleted, and there is no other copy of them.' : 'Its instructions are deleted here. Kepler does not keep another copy of them.',
      'Its conversations and the notes that only it can read are deleted.',
      known ? 'It leaves every team it is on, and the copies made for projects are deleted with it.' : 'It leaves every team it is on. The copies made of it for projects stay.',
    ],
  };
}

export const secretRemoval = (of: string, envVar: string | undefined): RemovalSummary =>
  removal('Clear', `the secret of ${of}`, ...secretLost(true, envVar), `${of} cannot sign in until you save another one.`);

export const rewindRemoval = (files: readonly { filePath: string; existed?: boolean }[], messages: boolean): RemovalSummary => {
  const names = (list: typeof files): string => list.map((file) => file.filePath).join(', ');
  const kept = files.filter((file) => file.existed !== false);
  const born = files.filter((file) => file.existed === false);
  return removal(
    'Rewind',
    files.length === 1 ? files[0]!.filePath : `${files.length} files`,
    ...(kept.length ? [`Written over with the copy kept before the edit: ${names(kept)}. What was changed in them since then is lost.`] : []),
    ...(born.length ? [`Deleted, because the edit created them: ${names(born)}. What was written in them since then is lost.`] : []),
    ...(messages ? ['The messages after that point are deleted from this conversation.'] : []),
  );
};

/** Undo of one edit, asked only when the file changed after it: the whole file goes back, later edits included. */
export const undoRemoval = (file: { filePath: string; existed?: boolean; afterSha256?: string }): RemovalSummary => {
  const { lost, ...rest } = rewindRemoval([file], false);
  const why = file.afterSha256 ? 'The file changed after this edit, so the other changes go away with it.' : 'Kepler cannot tell if the file changed after this edit. If it did, the other changes go away with it.';
  return { ...rest, lost: [why, ...lost] };
};

export const projectRemoval = (name: string): RemovalSummary =>
  removal(
    'Delete',
    name,
    'Its Brain notes, team, runs, task cards, goals, routines and documents are deleted.',
    'So are the agents made for it, its workflows and its link to the repositories.',
    'The folder of the code on this computer stays.',
  );

export const terminalRemoval = (verb: 'End' | 'Restart', program?: string): RemovalSummary =>
  removal(verb, 'the terminal', `${program ? `${program} is running in it and stops` : 'The program running in it stops'} at once. What it had not saved is lost.`, ...(verb === 'Restart' ? ['The text on the screen goes too.'] : []));

export const verticalRemoval = (vertical: { code: string; name: string }): RemovalSummary =>
  removal('Delete', `${vertical.code} ${vertical.name}`, 'Its description, instructions and routing words are deleted.', 'The agents and the tasks linked to it stay.');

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
