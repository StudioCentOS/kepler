import type { InstalledPlugin, LiveMarketplaceItem } from '../../../shared/storeCatalog';
import { api } from './apiClient';

type PluginSource = NonNullable<Parameters<typeof api.installStorePlugin>[0]['source']>;
const PLUGIN_SOURCES: readonly string[] = ['open_vsx', 'anthropic', 'openai', 'google', 'mcp_market'];

/** Installs one item of the Market, from its page or from the chat. Returns what to tell the owner. */
export async function installFromMarket(item: LiveMarketplaceItem): Promise<string> {
  if (item.notConnected) throw new Error(`${item.name} is not connected yet. ${item.notConnected}`);
  if (item.kind === 'mcp') {
    await api.installStoreMcpServer({
      curatedSlug: item.liveFromRegistry ? undefined : item.slug,
      name: item.name,
      slug: item.slug,
      description: item.description,
      transport: item.transport || (item.endpointUrl ? 'http' : 'stdio'),
      endpointUrl: item.endpointUrl,
      command: item.command,
      tools: item.tools,
      source: item.liveFromRegistry ? 'registry' : 'curated',
    });
    return `Installed MCP Server "${item.name}"`;
  }
  if (item.kind === 'skill') {
    const res = await api.installMarketplaceSkill({
      slug: item.slug,
      name: item.name,
      publisher: item.publisher,
      description: item.description,
      tags: item.tags,
      rawSkillUrl: item.rawSkillUrl,
      markdownBody: item.markdownBody,
    });
    return `Installed SKILL.md "${res.skill.name}"${res.fetchedLive ? ' (live from GitHub)' : ''}`;
  }
  await api.installStorePlugin({
    curatedSlug: item.liveFromRegistry ? undefined : item.slug,
    name: item.name,
    slug: item.slug,
    publisher: item.publisher,
    version: item.version,
    description: item.description,
    category: (item.category as InstalledPlugin['category']) || 'language',
    capabilities: item.capabilities,
    source: (PLUGIN_SOURCES.includes(item.source) ? item.source : 'antigravity') as PluginSource,
    docsUrl: item.docsUrl,
  });
  return `Installed "${item.name}"`;
}
