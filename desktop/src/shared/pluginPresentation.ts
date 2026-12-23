// How a plugin presents itself in the marketplace: which kind it is, what it needs before its
// tools work, and what blocks it. Pure data, so the detail sheet and the cards cannot disagree.

export type PluginStage = 'not-connected' | 'native' | 'installed' | 'configured' | 'needs-setup' | 'available' | 'disabled';

export type PluginTone = 'ok' | 'info' | 'warn' | 'muted';

export interface PluginFacts {
  builtIn?: boolean;
  setupRequired?: boolean;
  enabled?: boolean;
  hasSecret?: boolean;
  secretEnvVar?: string;
  companionMcpSlug?: string;
  endpointUrl?: string;
  /** What is missing, when nothing is behind the plugin. */
  notConnected?: string;
}

export interface PluginContext {
  /** Slugs of the MCP servers installed in this workspace. */
  installedMcpSlugs: ReadonlySet<string>;
}

export interface PluginRequirement {
  key: 'secret' | 'companion-mcp';
  label: string;
  detail: string;
  met: boolean;
}

export const PLUGIN_STAGE_LABELS: Record<PluginStage, string> = {
  'not-connected': 'Not connected yet',
  native: 'Native',
  installed: 'Installed',
  configured: 'Configured',
  'needs-setup': 'Needs setup',
  available: 'Available',
  disabled: 'Disabled',
};

export function pluginStageTone(stage: PluginStage): PluginTone {
  switch (stage) {
    case 'native':
    case 'installed':
      return 'ok';
    case 'configured':
      return 'info';
    case 'needs-setup':
      return 'warn';
    default:
      return 'muted';
  }
}

export function pluginRequirements(facts: PluginFacts, context: PluginContext): PluginRequirement[] {
  const out: PluginRequirement[] = [];
  if (facts.secretEnvVar) {
    out.push({
      key: 'secret',
      label: `Credential ${facts.secretEnvVar}`,
      detail: facts.hasSecret
        ? 'Stored in the workspace vault.'
        : 'Not stored yet. Configure opens a field and writes it to the vault.',
      met: Boolean(facts.hasSecret),
    });
  }
  if (facts.companionMcpSlug) {
    const installed = context.installedMcpSlugs.has(facts.companionMcpSlug.toLowerCase());
    out.push({
      key: 'companion-mcp',
      label: `Companion MCP server ${facts.companionMcpSlug}`,
      detail: installed ? 'Installed in this workspace.' : 'Starts with the agent that has this plugin.',
      // The agent gets the server with the plugin, installed by itself or not.
      met: true,
    });
  }
  return out;
}

/**
 * An installed plugin that declares requirements is only ready when all of them are met. The
 * server's `configured` flag counts an endpoint URL as configuration even when the plugin needs a
 * credential, so readiness is computed here from the requirements themselves.
 */
export function pluginStage(
  facts: PluginFacts & { installed: boolean },
  context: PluginContext,
): PluginStage {
  // Before everything else: installed or not, native or not, it gives an agent nothing.
  if (facts.notConnected) return 'not-connected';
  if (!facts.installed) return 'available';
  if (facts.enabled === false) return 'disabled';
  if (facts.builtIn) return 'native';
  if (facts.setupRequired) {
    return pluginRequirements(facts, context).every((requirement) => requirement.met)
      ? 'configured'
      : 'needs-setup';
  }
  return 'installed';
}

/** One sentence per thing that stops the plugin from working, in the order a reader can fix it. */
export function pluginDiagnostics(facts: PluginFacts & { installed: boolean }, context: PluginContext): string[] {
  const out: string[] = [];
  for (const requirement of pluginRequirements(facts, context)) {
    if (requirement.met) continue;
    out.push(`${requirement.label} is not set, so the plugin cannot authenticate.`);
  }
  if (facts.installed && facts.enabled === false) {
    out.push('The plugin is installed but disabled, so none of its capabilities run.');
  }
  return out;
}

export function pluginKindExplanation(stage: PluginStage): string {
  switch (stage) {
    case 'not-connected':
      return 'In the Market as an idea. It gives the agents nothing today.';
    case 'native':
      return 'Ships with Kepler as part of the base install. No download and no credential.';
    case 'installed':
      return 'Installed in this workspace from a catalog.';
    case 'configured':
      return 'Installed and configured: every declared requirement is present.';
    case 'needs-setup':
      return 'Installed but not usable yet: at least one declared requirement is missing.';
    case 'disabled':
      return 'Installed in this workspace, but paused.';
    case 'available':
    default:
      return 'In the catalog. Not installed in this workspace yet.';
  }
}
