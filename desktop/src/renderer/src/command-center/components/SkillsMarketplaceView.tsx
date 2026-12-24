import { useEffect, useMemo, useState, type FormEvent } from 'react';
import { curatedMcpSummary, curatedPluginSummary, extensionSummary, registryMcpSummary, skillSummary, pluginRemoval, secretRemoval, serverRemoval } from '../installSummary';
import { useAsk, usersOf } from './InstallConfirm';
import {
  Activity,
  Check,
  Download,
  KeyRound,
  Lock,
  Palette,
  Plug,
  Plus,
  Power,
  Puzzle,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
  Trash2,
} from 'lucide-react';
import type { AgentSkill, CapabilityRegistryEntry } from '../../../../shared/commandCenter';
import {
  CURATED_MCP_CATALOG,
  CURATED_PLUGIN_CATALOG,
  filterCatalogItems,
  type InstalledMcpServer,
  type InstalledPlugin,
  type StoreCategory,
} from '../../../../shared/storeCatalog';
import type { McpRegistryEntry, OpenVsxExtension } from '../../../../shared/workspaceTools';
import { api } from '../apiClient';
import { AUTCIR_THEMES, type AutCirThemeId } from '../themes';
import { ThemeStudioView } from '../views/ThemeStudioView';
import { EmptyStateCard, ListShowMore, SideSheet, StepStateBadge } from './UiStates';

export interface SkillsMarketplaceViewProps {
  skills: AgentSkill[];
  capabilities: CapabilityRegistryEntry[];
  mcpServers: InstalledMcpServer[];
  plugins: InstalledPlugin[];
  activeThemeId: AutCirThemeId;
  initialTab?: StoreCategory;
  allowedTabs?: StoreCategory[];
  hideHeader?: boolean;
  hideInstalledSkillsGrid?: boolean;
  canGovern: boolean;
  onSelectTheme: (themeId: AutCirThemeId) => void;
  onRefreshGovernor: () => Promise<void>;
  onRefreshStore: () => Promise<void>;
  onToast: (msg: string) => void;
}

interface CuratedSkillBlueprint {
  slug: string;
  name: string;
  category: 'Architecture' | 'Security' | 'Testing' | 'DevOps' | 'Code Review' | 'Database';
  description: string;
  requiredCapabilities: string[];
  markdownBody: string;
}

const CURATED_BLUEPRINTS: CuratedSkillBlueprint[] = [
  {
    slug: 'pr-diff-auditor',
    name: 'PR Diff & Regression Auditor',
    category: 'Code Review',
    description: 'Inspects pull request diffs for breaking API contracts, race conditions, and missing unit test coverage.',
    requiredCapabilities: ['github_mcp', 'git_diff'],
    markdownBody:
      '# PR Diff & Regression Auditor\n\n## Operating Rules\n- Compare changed public signatures against callers.\n- Flag missing error paths and boundary checks.\n- Emit concrete verification commands before sign-off.',
  },
  {
    slug: 'owasp-zero-trust-scan',
    name: 'OWASP & Secret Leak Guard',
    category: 'Security',
    description: 'Audits endpoints for SSRF, path traversal, auth bypass, secret leaks, and untrusted input sinks.',
    requiredCapabilities: ['sast_scanner', 'secret_scan'],
    markdownBody:
      '# OWASP & Secret Leak Guard\n\n## Checks\n1. Validate all external URLs with DNS SSRF protection.\n2. Confirm path confinement via path.resolve + path.sep.\n3. Verify RBAC middleware on every mutating route.',
  },
  {
    slug: 'playwright-visual-qa',
    name: 'Playwright Visual & Console QA',
    category: 'Testing',
    description: 'Launches the built web preview, verifies key journeys, inspects console/network errors, and captures screenshots.',
    requiredCapabilities: ['playwright_mcp', 'browser_qa'],
    markdownBody:
      '# Playwright Visual & Console QA\n\n## Protocol\n- Navigate all primary routes and exercise real interactions.\n- Assert zero uncaught console or 500 network errors.\n- Capture desktop and mobile screenshots for visual review.',
  },
  {
    slug: 'postgres-migration-safety',
    name: 'Zero-Downtime Schema & Migration Guard',
    category: 'Database',
    description: 'Reviews SQL migrations for table locks, destructive drops, missing indexes, and expand-contract safety.',
    requiredCapabilities: ['sql_analyzer'],
    markdownBody:
      '# Zero-Downtime Migration Guard\n\n## Invariants\n- Never issue unguarded DROP COLUMN or full table rewrites.\n- Use concurrent index creation and nullable expand phases.',
  },
  {
    slug: 'ci-pipeline-healer',
    name: 'CI/CD Pipeline Auto-Healer',
    category: 'DevOps',
    description: 'Diagnoses failing GitHub Actions logs, reproduces locally, applies minimal fixes, and verifies green tests.',
    requiredCapabilities: ['github_mcp', 'herdr_cli'],
    markdownBody:
      '# CI/CD Pipeline Auto-Healer\n\n## Loop\n1. Fetch failing job trace.\n2. Reproduce with focused vitest / typecheck command.\n3. Patch root cause and attach verification output.',
  },
  {
    slug: 'architecture-adr-scribe',
    name: 'Architecture Decision Record Scribe',
    category: 'Architecture',
    description: 'Synthesizes design decisions, tradeoffs, and invariants into Central Brain Memory and structured ADRs.',
    requiredCapabilities: ['brain_memory'],
    markdownBody:
      '# ADR Scribe\n\n## Output Format\n- Context & Constraints\n- Decision & Alternatives Rejected\n- Verification & Rollback Strategy',
  },
];

/** What the workspace does with a skill, in the words of its buttons. */
const SKILL_STATE: Record<AgentSkill['trustStatus'], string> = {
  approved: 'agents can use it',
  pending_review: 'waiting for your review',
  under_review: 'waiting for your review',
  quarantined: 'paused',
  deprecated: 'retired',
};

export function SkillsMarketplaceView({
  skills,
  capabilities,
  mcpServers,
  plugins,
  activeThemeId,
  initialTab = 'themes',
  allowedTabs,
  hideHeader = false,
  hideInstalledSkillsGrid = false,
  canGovern,
  onSelectTheme,
  onRefreshGovernor,
  onRefreshStore,
  onToast,
}: SkillsMarketplaceViewProps) {
  const [tab, setTab] = useState<StoreCategory>(initialTab);
  const [viewScope, setViewScope] = useState<'all' | 'marketplace' | 'installed'>('all');
  const [query, setQuery] = useState('');
  const [busy, setBusy] = useState(false);
  // Every install and every removal waits here until the person has read what it brings or takes away.
  const { ask, question } = useAsk();
  const askUninstallMcp = async (server: InstalledMcpServer) =>
    ask(serverRemoval(server, plugins, await usersOf('assigned_mcp_server_ids', server.id)), () => void handleUninstallMcp(server));
  const askUninstallPlugin = async (plugin: InstalledPlugin) =>
    ask(pluginRemoval(plugin, mcpServers, await usersOf('assigned_plugin_ids', plugin.id)), () => {
      setDetailPlugin(null);
      void handleUninstallPlugin(plugin);
    });
  const [skillsLimit, setSkillsLimit] = useState(12);
  const [mcpLimit, setMcpLimit] = useState(12);

  // Sync external tab navigation (e.g. Cmd+Shift+T or footer Palette icon -> Themes tab)
  useEffect(() => {
    setTab(initialTab);
  }, [initialTab]);

  // Custom skill authoring state
  const [showSkillForm, setShowSkillForm] = useState(false);
  const [skillName, setSkillName] = useState('');
  const [skillSlug, setSkillSlug] = useState('');
  const [skillDesc, setSkillDesc] = useState('');
  const [skillBody, setSkillBody] = useState('# Custom Skill\n\nDescribe the operating rules and verification steps.');

  // Custom plugin registration state
  const [showPluginForm, setShowPluginForm] = useState(false);
  const [pluginName, setPluginName] = useState('');
  const [pluginPublisher, setPluginPublisher] = useState('custom');
  const [pluginDesc, setPluginDesc] = useState('');
  const [pluginCategory, setPluginCategory] = useState<InstalledPlugin['category']>('devops');
  const [pluginCaps, setPluginCaps] = useState('lint, format, diagnostics');
  const [detailPlugin, setDetailPlugin] = useState<InstalledPlugin | null>(null);
  const detailPluginCurrent = detailPlugin ? plugins.find((p) => p.id === detailPlugin.id) ?? detailPlugin : null;

  // Custom MCP registration state
  const [showMcpForm, setShowMcpForm] = useState(false);
  const [mcpName, setMcpName] = useState('');
  const [mcpTransport, setMcpTransport] = useState<'http' | 'stdio'>('http');
  const [mcpEndpoint, setMcpEndpoint] = useState('');
  const [mcpCommand, setMcpCommand] = useState('');
  const [mcpDesc, setMcpDesc] = useState('');
  const [mcpCategory, setMcpCategory] = useState<InstalledMcpServer['category']>('code');
  const [vaultServerId, setVaultServerId] = useState<string | null>(null);
  const [vaultToken, setVaultToken] = useState('');
  const [vaultEnvVar, setVaultEnvVar] = useState('');

  // External registry live search state
  const [mcpRegistryEntries, setMcpRegistryEntries] = useState<McpRegistryEntry[]>([]);
  const [mcpRegistryLoading, setMcpRegistryLoading] = useState(false);
  const [mcpRegistryNote, setMcpRegistryNote] = useState('');

  const [vsxEntries, setVsxEntries] = useState<OpenVsxExtension[]>([]);
  const [vsxLoading, setVsxLoading] = useState(false);
  const [vsxNote, setVsxNote] = useState('');

  const installedSkillSlugs = useMemo(() => new Set(skills.map((s) => s.slug.toLowerCase())), [skills]);
  const installedMcpSlugs = useMemo(() => new Set(mcpServers.map((s) => s.slug.toLowerCase())), [mcpServers]);
  const installedPluginSlugs = useMemo(() => new Set(plugins.map((p) => p.slug.toLowerCase())), [plugins]);

  const filteredInstalledSkills = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return skills;
    return skills.filter((s) => `${s.name} ${s.slug} ${s.description}`.toLowerCase().includes(q));
  }, [skills, query]);

  const filteredBlueprints = useMemo(() => {
    const q = query.trim().toLowerCase();
    return CURATED_BLUEPRINTS.filter(
      (b) => !q || `${b.name} ${b.slug} ${b.category} ${b.description}`.toLowerCase().includes(q),
    );
  }, [query]);

  const filteredCuratedMcps = useMemo(() => filterCatalogItems(CURATED_MCP_CATALOG, query), [query]);
  const filteredInstalledMcps = useMemo(() => filterCatalogItems(mcpServers, query), [mcpServers, query]);

  const filteredCuratedPlugins = useMemo(() => filterCatalogItems(CURATED_PLUGIN_CATALOG, query), [query]);
  const filteredInstalledPlugins = useMemo(() => filterCatalogItems(plugins, query), [plugins, query]);

  const filteredCaps = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return capabilities;
    return capabilities.filter((c) =>
      `${c.providerName} ${c.id} ${c.protocol} ${c.tools.map((t) => t.name).join(' ')}`.toLowerCase().includes(q),
    );
  }, [capabilities, query]);

  // --- Skill Handlers ---
  const handleInstallBlueprint = async (bp: CuratedSkillBlueprint) => {
    setBusy(true);
    try {
      const { skill } = await api.ingestAgentSkill({
        slug: bp.slug,
        name: bp.name,
        description: bp.description,
        category: bp.category,
        markdownBody: bp.markdownBody,
        version: '1.0.0',
        sourceType: 'local_skill_md',
      });
      if (skill.trustStatus !== 'approved') {
        await api.reviewAgentSkill(skill.id, 'approve');
      }
      await onRefreshGovernor();
      onToast(`Installed skill "${bp.name}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to install skill');
    } finally {
      setBusy(false);
    }
  };

  const handlePublishCustomSkill = async (e: FormEvent) => {
    e.preventDefault();
    if (!skillName.trim()) return;
    const slug = (skillSlug.trim() || skillName.trim())
      .toLowerCase()
      .replace(/[^a-z0-9-]+/g, '-')
      .replace(/^-+|-+$/g, '');
    setBusy(true);
    try {
      const { skill } = await api.ingestAgentSkill({
        slug,
        name: skillName.trim(),
        description: skillDesc.trim() || 'Custom engineering skill',
        markdownBody: skillBody.trim() || `# ${skillName.trim()}`,
        version: '1.0.0',
        sourceType: 'local_skill_md',
      });
      if (skill.trustStatus !== 'approved') {
        await api.reviewAgentSkill(skill.id, 'approve');
      }
      setSkillName('');
      setSkillSlug('');
      setSkillDesc('');
      setShowSkillForm(false);
      await onRefreshGovernor();
      onToast(`Published custom skill "${slug}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to publish skill');
    } finally {
      setBusy(false);
    }
  };

  const handleToggleSkillTrust = async (skill: AgentSkill) => {
    setBusy(true);
    try {
      const decision = skill.trustStatus === 'approved' ? 'quarantine' : 'approve';
      await api.reviewAgentSkill(skill.id, decision);
      await onRefreshGovernor();
      onToast(`${skill.name} is now ${decision === 'approve' ? 'approved' : 'quarantined'}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update skill status');
    } finally {
      setBusy(false);
    }
  };

  // --- MCP Handlers ---
  const handleInstallCuratedMcp = async (slug: string, name: string) => {
    setBusy(true);
    try {
      await api.installStoreMcpServer({ curatedSlug: slug });
      await onRefreshStore();
      onToast(`Installed MCP server "${name}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to install MCP server');
    } finally {
      setBusy(false);
    }
  };

  const handleInstallRegistryMcp = async (entry: McpRegistryEntry) => {
    setBusy(true);
    try {
      const rawUrl = entry.remote ?? entry.source;
      const endpointUrl = rawUrl && rawUrl.startsWith('https://') ? rawUrl : undefined;
      await api.installStoreMcpServer({
        name: entry.name,
        slug: entry.name,
        description: entry.description || 'Official MCP registry server',
        transport: endpointUrl ? 'http' : 'stdio',
        endpointUrl,
        command: endpointUrl ? undefined : `npx -y ${entry.name}`,
        source: 'registry',
      });
      await onRefreshStore();
      onToast(`Installed MCP "${entry.name}" from registry`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to install MCP from registry');
    } finally {
      setBusy(false);
    }
  };

  const handleRegisterCustomMcp = async (e: FormEvent) => {
    e.preventDefault();
    if (!mcpName.trim()) return;
    setBusy(true);
    try {
      await api.installStoreMcpServer({
        name: mcpName.trim(),
        description: mcpDesc.trim() || 'Custom Model Context Protocol server',
        transport: mcpTransport,
        endpointUrl: mcpTransport === 'http' ? mcpEndpoint.trim() : undefined,
        command: mcpTransport === 'stdio' ? mcpCommand.trim() : undefined,
        category: mcpCategory,
        source: 'custom',
      });
      setMcpName('');
      setMcpEndpoint('');
      setMcpCommand('');
      setMcpDesc('');
      setShowMcpForm(false);
      await onRefreshStore();
      onToast(`Registered MCP server "${mcpName.trim()}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to register custom MCP');
    } finally {
      setBusy(false);
    }
  };

  const handleToggleMcp = async (server: InstalledMcpServer) => {
    setBusy(true);
    try {
      await api.updateStoreMcpServer(server.id, { enabled: !server.enabled });
      await onRefreshStore();
      onToast(`${server.name} ${server.enabled ? 'disabled' : 'enabled'}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to toggle MCP server');
    } finally {
      setBusy(false);
    }
  };

  const handleProbeMcp = async (server: InstalledMcpServer) => {
    setBusy(true);
    try {
      const res = await api.probeStoreMcpServer(server.id);
      await onRefreshStore();
      onToast(
        res.ok
          ? `${server.name} connected${res.latencyMs ? ` (${res.latencyMs}ms)` : ''}`
          : `${server.name}: ${res.server.lastError || 'probe failed'}`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to probe MCP server');
    } finally {
      setBusy(false);
    }
  };

  const handleUninstallMcp = async (server: InstalledMcpServer) => {
    setBusy(true);
    try {
      await api.deleteStoreMcpServer(server.id);
      await onRefreshStore();
      onToast(`Removed MCP server "${server.name}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to remove MCP server');
    } finally {
      setBusy(false);
    }
  };

  const handleSaveMcpSecret = async (e: FormEvent, server: InstalledMcpServer) => {
    e.preventDefault();
    if (!vaultToken.trim()) return;
    setBusy(true);
    try {
      await api.setStoreMcpSecret(server.id, vaultToken.trim(), vaultEnvVar.trim() || undefined);
      setVaultToken('');
      setVaultEnvVar('');
      setVaultServerId(null);
      await onRefreshStore();
      onToast(`Encrypted token stored in AES-256-GCM vault for "${server.name}".`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to store MCP secret');
    } finally {
      setBusy(false);
    }
  };

  const handleClearMcpSecret = async (server: InstalledMcpServer) => {
    setBusy(true);
    try {
      await api.clearStoreMcpSecret(server.id);
      setVaultServerId(null);
      await onRefreshStore();
      onToast(`Cleared vaulted credential for "${server.name}".`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to clear MCP secret');
    } finally {
      setBusy(false);
    }
  };

  const handleSearchMcpRegistry = async () => {
    setMcpRegistryLoading(true);
    setMcpRegistryNote('');
    try {
      const res = await api.searchMcpRegistry(query.trim());
      setMcpRegistryEntries(res.entries ?? []);
      if ((res.entries ?? []).length === 0) setMcpRegistryNote('No matching servers in official MCP registry.');
    } catch (err) {
      setMcpRegistryNote(err instanceof Error ? err.message : 'Registry search unavailable');
    } finally {
      setMcpRegistryLoading(false);
    }
  };

  // --- Plugin Handlers ---
  const handleInstallCuratedPlugin = async (slug: string, name: string) => {
    setBusy(true);
    try {
      await api.installStorePlugin({ curatedSlug: slug });
      await onRefreshStore();
      onToast(`Installed plugin "${name}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to install plugin');
    } finally {
      setBusy(false);
    }
  };

  const handleInstallVsxPlugin = async (ext: OpenVsxExtension) => {
    setBusy(true);
    try {
      const displayLabel = ext.title || ext.name;
      await api.installStorePlugin({
        name: displayLabel,
        slug: `${ext.namespace}-${ext.name}`,
        publisher: ext.namespace,
        version: ext.version || '1.0.0',
        description: ext.description || 'OpenVSX IDE Extension',
        source: 'open_vsx',
      });
      await onRefreshStore();
      onToast(`Installed extension "${displayLabel}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to install extension');
    } finally {
      setBusy(false);
    }
  };

  const handleTogglePlugin = async (plugin: InstalledPlugin) => {
    setBusy(true);
    try {
      await api.updateStorePlugin(plugin.id, { enabled: !plugin.enabled });
      await onRefreshStore();
      onToast(`${plugin.name} ${plugin.enabled ? 'disabled' : 'enabled'}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update plugin');
    } finally {
      setBusy(false);
    }
  };

  const handleCreateCustomPlugin = async (e: FormEvent) => {
    e.preventDefault();
    if (!pluginName.trim()) return;
    setBusy(true);
    try {
      const caps = pluginCaps
        .split(',')
        .map((c) => c.trim())
        .filter(Boolean);
      await api.installStorePlugin({
        name: pluginName.trim(),
        publisher: pluginPublisher.trim() || 'custom',
        description: pluginDesc.trim() || 'Custom engineering IDE plugin',
        category: pluginCategory,
        capabilities: caps.length > 0 ? caps : [pluginCategory],
        source: 'custom',
      });
      setPluginName('');
      setPluginDesc('');
      setShowPluginForm(false);
      await onRefreshStore();
      onToast(`Created custom plugin "${pluginName.trim()}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create custom plugin');
    } finally {
      setBusy(false);
    }
  };

  const handleUninstallPlugin = async (plugin: InstalledPlugin) => {
    setBusy(true);
    try {
      await api.deleteStorePlugin(plugin.id);
      await onRefreshStore();
      onToast(`Uninstalled plugin "${plugin.name}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to remove plugin');
    } finally {
      setBusy(false);
    }
  };

  const handleSearchOpenVsx = async () => {
    setVsxLoading(true);
    setVsxNote('');
    try {
      const res = await api.searchOpenVsx(query.trim() || 'typescript');
      setVsxEntries(res.entries ?? []);
      if ((res.entries ?? []).length === 0) setVsxNote('No matching extensions on OpenVSX.');
    } catch (err) {
      setVsxNote(err instanceof Error ? err.message : 'OpenVSX lookup unavailable');
    } finally {
      setVsxLoading(false);
    }
  };

  // --- Policy Handler ---
  const handleUpdateCapabilityToolPolicy = async (
    cap: CapabilityRegistryEntry,
    toolName: string,
    mode: 'allow' | 'require_approval' | 'block',
  ) => {
    setBusy(true);
    try {
      const body =
        mode === 'block'
          ? { allowedByPolicy: false, requiresApproval: true }
          : mode === 'require_approval'
            ? { allowedByPolicy: true, requiresApproval: true }
            : { allowedByPolicy: true, requiresApproval: false };
      await api.updateCapabilityToolPolicy(cap.id, toolName, body);
      await onRefreshGovernor();
      onToast(`Updated policy for ${cap.providerName}/${toolName} → ${mode}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update policy');
    } finally {
      setBusy(false);
    }
  };

  const enabledMcpCount = mcpServers.filter((m) => m.enabled).length;
  const enabledPluginCount = plugins.filter((p) => p.enabled).length;
  const approvedSkillCount = skills.filter((s) => s.trustStatus === 'approved').length;

  const visibleTabs = useMemo<StoreCategory[]>(
    () => (allowedTabs && allowedTabs.length > 0 ? allowedTabs : ['themes', 'skills', 'mcp', 'plugins', 'policies']),
    [allowedTabs],
  );
  const resolvedTab = visibleTabs.includes(tab) ? tab : visibleTabs[0];

  return (
    <div className={hideHeader ? 'cc-stack-md' : 'kp-market-wrap'}>
      {!hideHeader ? (
        <div className="kp-market-header">
          <div>
            <h1 className="kp-market-title">Plugins &amp; Customizations</h1>
            <p className="kp-market-sub">
              {AUTCIR_THEMES.length} themes · {approvedSkillCount} active skills · {enabledMcpCount} enabled MCP servers · {enabledPluginCount} active plugins
            </p>
          </div>

          <div className="kp-market-actions">
            {resolvedTab !== 'themes' && resolvedTab !== 'policies' && (
              <div className="kp-segmented" role="group" aria-label="Filter scope">
                <button
                  type="button"
                  className={`kp-segmented-btn ${viewScope === 'all' ? 'active' : ''}`}
                  onClick={() => setViewScope('all')}
                >
                  All
                </button>
                <button
                  type="button"
                  className={`kp-segmented-btn ${viewScope === 'installed' ? 'active' : ''}`}
                  onClick={() => setViewScope('installed')}
                >
                  Installed
                </button>
                <button
                  type="button"
                  className={`kp-segmented-btn ${viewScope === 'marketplace' ? 'active' : ''}`}
                  onClick={() => setViewScope('marketplace')}
                >
                  Marketplace
                </button>
              </div>
            )}
            {resolvedTab === 'skills' && canGovern && (
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                onClick={() => setShowSkillForm((v) => !v)}
              >
                <Plus size={12} />
                New SKILL.md
              </button>
            )}
            {resolvedTab === 'mcp' && canGovern && (
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                onClick={() => setShowMcpForm((v) => !v)}
              >
                <Plus size={12} />
                Add Custom MCP
              </button>
            )}
            {resolvedTab === 'plugins' && canGovern && (
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                onClick={() => setShowPluginForm((v) => !v)}
              >
                <Plus size={12} />
                New Custom Plugin
              </button>
            )}
            <button
              type="button"
              className="cc-btn cc-btn-sm"
              disabled={busy}
              onClick={() => void Promise.all([onRefreshGovernor(), onRefreshStore()])}
            >
              <RefreshCw size={12} />
              Refresh
            </button>
          </div>
        </div>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          {resolvedTab !== 'themes' && resolvedTab !== 'policies' ? (
            <div className="kp-segmented" role="group" aria-label="Filter scope">
              <button
                type="button"
                className={`kp-segmented-btn ${viewScope === 'all' ? 'active' : ''}`}
                onClick={() => setViewScope('all')}
              >
                All
              </button>
              <button
                type="button"
                className={`kp-segmented-btn ${viewScope === 'installed' ? 'active' : ''}`}
                onClick={() => setViewScope('installed')}
              >
                Installed
              </button>
              <button
                type="button"
                className={`kp-segmented-btn ${viewScope === 'marketplace' ? 'active' : ''}`}
                onClick={() => setViewScope('marketplace')}
              >
                Marketplace
              </button>
            </div>
          ) : (
            <span />
          )}
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            {resolvedTab === 'skills' && canGovern && (
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                onClick={() => setShowSkillForm((v) => !v)}
              >
                <Plus size={12} />
                New SKILL.md
              </button>
            )}
            {resolvedTab === 'mcp' && canGovern && (
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                onClick={() => setShowMcpForm((v) => !v)}
              >
                <Plus size={12} />
                Add Custom MCP
              </button>
            )}
            {resolvedTab === 'plugins' && canGovern && (
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                onClick={() => setShowPluginForm((v) => !v)}
              >
                <Plus size={12} />
                New Custom Plugin
              </button>
            )}
            <button
              type="button"
              className="cc-btn cc-btn-sm"
              disabled={busy}
              onClick={() => void Promise.all([onRefreshGovernor(), onRefreshStore()])}
            >
              <RefreshCw size={12} />
              Refresh
            </button>
          </div>
        </div>
      )}

      {/* Unified Store Navigation Bar */}
      {(visibleTabs.length > 1 || resolvedTab !== 'themes') && (
        <div className="kp-market-toolbar">
          {visibleTabs.length > 1 && (
            <div className="kp-market-tabs" role="tablist" aria-label="IDE Store categories">
              {visibleTabs.includes('themes') && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={resolvedTab === 'themes'}
                  className={`kp-market-tab ${resolvedTab === 'themes' ? 'active' : ''}`}
                  onClick={() => setTab('themes')}
                >
                  <Palette size={13} />
                  Themes ({AUTCIR_THEMES.length})
                </button>
              )}
              {visibleTabs.includes('skills') && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={resolvedTab === 'skills'}
                  className={`kp-market-tab ${resolvedTab === 'skills' ? 'active' : ''}`}
                  onClick={() => setTab('skills')}
                >
                  <Sparkles size={13} />
                  Skills ({skills.length})
                </button>
              )}
              {visibleTabs.includes('mcp') && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={resolvedTab === 'mcp'}
                  className={`kp-market-tab ${resolvedTab === 'mcp' ? 'active' : ''}`}
                  onClick={() => setTab('mcp')}
                >
                  <Plug size={13} />
                  MCP Servers ({mcpServers.length})
                </button>
              )}
              {visibleTabs.includes('plugins') && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={resolvedTab === 'plugins'}
                  className={`kp-market-tab ${resolvedTab === 'plugins' ? 'active' : ''}`}
                  onClick={() => setTab('plugins')}
                >
                  <Puzzle size={13} />
                  Plugins ({plugins.length})
                </button>
              )}
              {visibleTabs.includes('policies') && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={resolvedTab === 'policies'}
                  className={`kp-market-tab ${resolvedTab === 'policies' ? 'active' : ''}`}
                  onClick={() => setTab('policies')}
                >
                  <ShieldCheck size={13} />
                  Tool Policies ({capabilities.length})
                </button>
              )}
            </div>
          )}

          {resolvedTab !== 'themes' && (
            <div className="kp-market-search">
              <Search size={13} />
              <input
                aria-label="Search IDE Store"
                placeholder={
                  resolvedTab === 'mcp'
                    ? 'Filter MCP servers or search official registry...'
                    : resolvedTab === 'plugins'
                      ? 'Filter IDE plugins or search OpenVSX...'
                      : 'Search skills & tool policies...'
                }
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
            </div>
          )}
        </div>
      )}

      {/* TAB 1: IDE THEMES */}
      {resolvedTab === 'themes' && (
        <ThemeStudioView
          activeThemeId={activeThemeId}
          onSelectTheme={onSelectTheme}
        />
      )}

      {/* TAB 2: SKILLS */}
      {resolvedTab === 'skills' && (
        <div className="cc-stack-lg">
          <SideSheet
            open={showSkillForm && canGovern}
            title="New SKILL.md"
            subtitle="Author an engineering skill and approve it for agents."
            onClose={() => setShowSkillForm(false)}
          >
            <form className="cc-stack-md" onSubmit={(e) => void handlePublishCustomSkill(e)}>
              <input
                aria-label="Skill name"
                className="cc-input"
                placeholder="Skill name (e.g. Webhook Verifier)"
                value={skillName}
                onChange={(e) => setSkillName(e.target.value)}
                required
              />
              <input
                aria-label="Skill slug"
                className="cc-input cc-mono"
                placeholder="slug (optional)"
                value={skillSlug}
                onChange={(e) => setSkillSlug(e.target.value)}
              />
              <input
                aria-label="Skill description"
                className="cc-input"
                placeholder="Short description of what agents gain from this SKILL.md"
                value={skillDesc}
                onChange={(e) => setSkillDesc(e.target.value)}
              />
              <textarea
                aria-label="SKILL.md markdown body"
                className="cc-textarea cc-mono"
                rows={8}
                value={skillBody}
                onChange={(e) => setSkillBody(e.target.value)}
              />
              <div className="kp-market-form-foot">
                <button type="button" className="cc-btn kp-touch-btn" onClick={() => setShowSkillForm(false)}>
                  Cancel
                </button>
                <button type="submit" className="cc-btn cc-btn-primary kp-touch-btn" disabled={busy || !skillName.trim()}>
                  Publish SKILL.md
                </button>
              </div>
            </form>
          </SideSheet>

          {!hideInstalledSkillsGrid && viewScope !== 'marketplace' && (
          <div>
            <div className="kp-market-section-title">Installed Skills ({filteredInstalledSkills.length})</div>
            {filteredInstalledSkills.length === 0 ? (
              <EmptyStateCard
                icon={<Sparkles size={18} />}
                title="No matching installed skills"
                description={query ? `No installed skills match "${query}".` : 'Install a blueprint below or publish a custom SKILL.md.'}
                actionLabel={query ? 'Clear search' : canGovern ? 'New SKILL.md' : undefined}
                onAction={query ? () => setQuery('') : canGovern ? () => setShowSkillForm(true) : undefined}
              />
            ) : (
              <>
                <div className="kp-market-grid">
                  {filteredInstalledSkills.slice(0, skillsLimit).map((skill) => (
                    <div key={skill.id} className="kp-market-card">
                      <div className="kp-market-card-head">
                        <div style={{ minWidth: 0 }}>
                          <div className="kp-market-card-name">{skill.name}</div>
                          <div className="kp-market-card-slug cc-mono">
                            {skill.slug} · v{skill.version} · {SKILL_STATE[skill.trustStatus]}
                          </div>
                        </div>
                      </div>
                      <p className="kp-market-card-desc">{skill.description}</p>
                      <div className="kp-market-card-foot">
                        <span className="cc-row-meta" style={{ marginTop: 0 }}>
                          {skill.allowedTools.length > 0
                            ? `Tools: ${skill.allowedTools.join(', ')}`
                            : `By ${skill.owner}`}
                        </span>
                        {canGovern && (
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm"
                            disabled={busy}
                            onClick={() => void handleToggleSkillTrust(skill)}
                          >
                            {skill.trustStatus === 'approved' ? 'Pause' : 'Approve'}
                          </button>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
                <ListShowMore
                  remaining={filteredInstalledSkills.length - skillsLimit}
                  total={filteredInstalledSkills.length}
                  onShowMore={() => setSkillsLimit((n) => n + 12)}
                />
              </>
            )}
          </div>
          )}

          {viewScope !== 'installed' && (
          <div>
            <div className="kp-market-section-title">Curated Engineering Blueprints</div>
            <div className="kp-market-grid">
              {filteredBlueprints.map((bp) => {
                const isInstalled = installedSkillSlugs.has(bp.slug.toLowerCase());
                return (
                  <div key={bp.slug} className="kp-market-card">
                    <div className="kp-market-card-head">
                      <div style={{ minWidth: 0 }}>
                        <div className="kp-market-card-name">{bp.name}</div>
                        <div className="kp-market-card-slug cc-mono">
                          {bp.slug} · {bp.category}
                        </div>
                      </div>
                    </div>
                    <p className="kp-market-card-desc">{bp.description}</p>
                    <div className="kp-market-card-foot">
                      <span className="cc-row-meta" style={{ marginTop: 0 }}>
                        {bp.requiredCapabilities.join(', ')}
                      </span>
                      <button
                        type="button"
                        className={isInstalled ? 'cc-btn cc-btn-sm' : 'cc-btn cc-btn-primary cc-btn-sm'}
                        disabled={busy || isInstalled || !canGovern}
                        onClick={() => ask(skillSummary(bp), () => void handleInstallBlueprint(bp))}
                      >
                        {isInstalled ? <Check size={12} /> : <Download size={12} />}
                        {isInstalled ? 'Installed' : 'Install'}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
          )}
        </div>
      )}

      {/* TAB 3: MCP SERVERS */}
      {resolvedTab === 'mcp' && (
        <div className="cc-stack-lg">
          <SideSheet
            open={showMcpForm && canGovern}
            title="Add Custom MCP Server"
            subtitle="Register a Streamable HTTP endpoint or local stdio bridge."
            onClose={() => setShowMcpForm(false)}
          >
            <form className="cc-stack-md" onSubmit={(e) => void handleRegisterCustomMcp(e)}>
              <input
                aria-label="MCP server name"
                className="cc-input"
                placeholder="MCP server name (e.g. Internal Docs MCP)"
                value={mcpName}
                onChange={(e) => setMcpName(e.target.value)}
                required
              />
              <select
                aria-label="MCP transport"
                className="cc-select"
                value={mcpTransport}
                onChange={(e) => setMcpTransport(e.target.value as 'http' | 'stdio')}
              >
                <option value="http">Streamable HTTP (HTTPS)</option>
                <option value="stdio">Local stdio command</option>
              </select>
              <select
                aria-label="MCP category"
                className="cc-select"
                value={mcpCategory}
                onChange={(e) => setMcpCategory(e.target.value as InstalledMcpServer['category'])}
              >
                <option value="code">Code</option>
                <option value="docs">Docs</option>
                <option value="data">Data</option>
                <option value="browser">Browser</option>
                <option value="ops">Ops</option>
                <option value="memory">Memory</option>
              </select>
              {mcpTransport === 'http' ? (
                <input
                  aria-label="MCP endpoint URL"
                  className="cc-input cc-mono"
                  placeholder="https://mcp.example.com/mcp"
                  value={mcpEndpoint}
                  onChange={(e) => setMcpEndpoint(e.target.value)}
                  required
                />
              ) : (
                <input
                  aria-label="MCP stdio command"
                  className="cc-input cc-mono"
                  placeholder="npx -y @modelcontextprotocol/server-..."
                  value={mcpCommand}
                  onChange={(e) => setMcpCommand(e.target.value)}
                  required
                />
              )}
              <input
                aria-label="MCP description"
                className="cc-input"
                placeholder="What capabilities does this MCP expose to agents?"
                value={mcpDesc}
                onChange={(e) => setMcpDesc(e.target.value)}
              />
              <div className="kp-market-form-foot">
                <button type="button" className="cc-btn kp-touch-btn" onClick={() => setShowMcpForm(false)}>
                  Cancel
                </button>
                <button type="submit" className="cc-btn cc-btn-primary kp-touch-btn" disabled={busy || !mcpName.trim()}>
                  Install MCP Server
                </button>
              </div>
            </form>
          </SideSheet>

          {viewScope !== 'marketplace' && (
          <div>
            <div className="kp-market-section-title">
              Installed MCP Servers ({filteredInstalledMcps.length} · {enabledMcpCount} active in agent context)
            </div>
            <div className="kp-market-grid">
              {filteredInstalledMcps.slice(0, mcpLimit).map((srv) => (
                <div key={srv.id} className="kp-market-card">
                  <div className="kp-market-card-head">
                    <div style={{ minWidth: 0 }}>
                      <div className="kp-market-card-name" style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                        <span>{srv.name}</span>
                        {srv.hasSecret && (
                          <span
                            className="cc-mono"
                            style={{
                              display: 'inline-flex',
                              alignItems: 'center',
                              gap: 4,
                              fontSize: 'var(--cc-fs-xs)',
                              padding: '1px 4px',
                              borderRadius: 'var(--cc-radius-sm)',
                              background: 'color-mix(in srgb, var(--cc-ok) 15%, transparent)',
                              color: 'var(--cc-ok)',
                            }}
                          >
                            <Lock size={9} />
                            Vault Token Saved
                          </span>
                        )}
                      </div>
                      <div className="kp-market-card-slug cc-mono">
                        {srv.transport === 'stdio' ? 'Stdio Bridge' : 'HTTP JSON-RPC'} · {srv.category} · {srv.enabled ? 'active' : 'paused'} · {srv.tools.length} tools
                        {srv.secretEnvVar ? ` · ${srv.secretEnvVar}` : ''}
                      </div>
                    </div>
                  </div>
                  <p className="kp-market-card-desc">{srv.description}</p>
                  <div className="cc-row-meta cc-mono" style={{ marginTop: 0 }}>
                    {srv.endpointUrl || srv.command || srv.slug}
                  </div>
                  {srv.lastError && (
                    <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-danger)' }}>{srv.lastError}</div>
                  )}
                  {vaultServerId === srv.id && canGovern && (
                    <form
                      onSubmit={(e) => void handleSaveMcpSecret(e, srv)}
                      style={{
                        display: 'flex',
                        flexDirection: 'column',
                        gap: 8,
                        padding: 8,
                        marginTop: 4,
                        borderRadius: 'var(--cc-radius-sm)',
                        border: '1px solid var(--cc-border)',
                        background: 'var(--cc-bg)',
                      }}
                    >
                      <input
                        aria-label={`Encrypted secret token for ${srv.name}`}
                        type="password"
                        autoComplete="new-password"
                        className="cc-input cc-mono"
                        placeholder="Bearer token / API key (AES-256-GCM encrypted)"
                        value={vaultToken}
                        onChange={(e) => setVaultToken(e.target.value)}
                        required
                      />
                      <input
                        aria-label={`Secret environment variable for ${srv.name}`}
                        className="cc-input cc-mono"
                        placeholder={srv.transport === 'stdio' ? 'Env var name (e.g. GITHUB_TOKEN)' : 'Optional env var alias'}
                        value={vaultEnvVar}
                        onChange={(e) => setVaultEnvVar(e.target.value)}
                      />
                      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 4 }}>
                        {srv.hasSecret && (
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm"
                            style={{ marginRight: 'auto', color: 'var(--cc-danger)' }}
                            disabled={busy}
                            onClick={() => ask(secretRemoval(srv.name, srv.secretEnvVar), () => void handleClearMcpSecret(srv))}
                          >
                            Clear Vault
                          </button>
                        )}
                        <button type="button" className="cc-btn cc-btn-sm" onClick={() => setVaultServerId(null)}>
                          Cancel
                        </button>
                        <button type="submit" className="cc-btn cc-btn-primary cc-btn-sm" disabled={busy || !vaultToken.trim()}>
                          Save to Vault
                        </button>
                      </div>
                    </form>
                  )}
                  <div className="kp-market-card-foot">
                    <span className="cc-row-meta" style={{ marginTop: 0 }}>
                      {srv.tools.slice(0, 3).join(', ')}
                    </span>
                    {canGovern && (
                      <div style={{ display: 'flex', gap: 4 }}>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          disabled={busy}
                          onClick={() => {
                            setVaultServerId(vaultServerId === srv.id ? null : srv.id);
                            setVaultToken('');
                            setVaultEnvVar(srv.secretEnvVar || '');
                          }}
                          title="Manage encrypted secret credential"
                        >
                          <KeyRound size={11} />
                          Vault
                        </button>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          disabled={busy}
                          onClick={() => void handleProbeMcp(srv)}
                          title="Probe connection"
                        >
                          <Activity size={11} />
                          Test
                        </button>
                        <button
                          type="button"
                          className={srv.enabled ? 'cc-btn cc-btn-sm' : 'cc-btn cc-btn-primary cc-btn-sm'}
                          disabled={busy}
                          onClick={() => void handleToggleMcp(srv)}
                        >
                          <Power size={11} />
                          {srv.enabled ? 'Disable' : 'Enable'}
                        </button>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          disabled={busy}
                          aria-label={`Remove ${srv.name}`}
                          onClick={() => void askUninstallMcp(srv)}
                        >
                          <Trash2 size={11} />
                        </button>
                      </div>
                    )}
                  </div>
                </div>
              ))}
            </div>
          </div>
          )}

          {viewScope !== 'installed' && (
          <>
          <div>
            <div className="kp-market-section-title">Curated Developer MCP Catalog</div>
            <div className="kp-market-grid">
              {filteredCuratedMcps.map((item) => {
                const isInstalled = installedMcpSlugs.has(item.slug.toLowerCase());
                return (
                  <div key={item.slug} className="kp-market-card">
                    <div className="kp-market-card-head">
                      <div style={{ minWidth: 0 }}>
                        <div className="kp-market-card-name">{item.name}</div>
                        <div className="kp-market-card-slug cc-mono">
                          {item.transport} · {item.category} · {item.tools.length} tools
                        </div>
                      </div>
                    </div>
                    <p className="kp-market-card-desc">{item.description}</p>
                    <div className="kp-market-card-foot">
                      <span className="cc-row-meta cc-mono" style={{ marginTop: 0 }}>
                        {item.tools.slice(0, 3).join(', ')}
                      </span>
                      <button
                        type="button"
                        className={isInstalled ? 'cc-btn cc-btn-sm' : 'cc-btn cc-btn-primary cc-btn-sm'}
                        disabled={busy || isInstalled || !canGovern}
                        onClick={() => ask(curatedMcpSummary(item), () => void handleInstallCuratedMcp(item.slug, item.name))}
                      >
                        {isInstalled ? <Check size={12} /> : <Download size={12} />}
                        {isInstalled ? 'Installed' : 'Install'}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>

          <div>
            <div className="kp-market-inline-bar">
              <span className="kp-market-section-title" style={{ margin: 0 }}>
                Live Official MCP Registry Search
              </span>
              <button
                type="button"
                className="cc-btn cc-btn-sm"
                disabled={mcpRegistryLoading}
                onClick={() => void handleSearchMcpRegistry()}
              >
                <Search size={12} />
                {mcpRegistryLoading ? 'Searching…' : 'Search Official Registry'}
              </button>
            </div>
            {mcpRegistryNote && <div className="cc-row-meta">{mcpRegistryNote}</div>}
            {mcpRegistryEntries.length > 0 && (
              <div className="kp-market-grid" style={{ marginTop: 12 }}>
                {mcpRegistryEntries.map((entry) => (
                  <div key={entry.name} className="kp-market-card">
                    <div className="kp-market-card-head">
                      <div style={{ minWidth: 0 }}>
                        <div className="kp-market-card-name">{entry.name}</div>
                        <div className="kp-market-card-slug cc-mono">
                          {entry.name} {entry.version ? `· v${entry.version}` : ''}
                        </div>
                      </div>
                    </div>
                    <p className="kp-market-card-desc">{entry.description || 'Model Context Protocol server'}</p>
                    <div className="kp-market-card-foot">
                      <span className="cc-row-meta" style={{ marginTop: 0 }}>
                        {entry.remote || entry.source || 'stdio package'}
                      </span>
                      <button
                        type="button"
                        className="cc-btn cc-btn-primary cc-btn-sm"
                        disabled={busy || !canGovern}
                        onClick={() => ask(registryMcpSummary(entry), () => void handleInstallRegistryMcp(entry))}
                      >
                        <Download size={12} />
                        Install
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
          </>
          )}
        </div>
      )}

      {/* TAB 4: PLUGINS & IDE EXTENSIONS */}
      {resolvedTab === 'plugins' && (
        <div className="cc-stack-lg">
          <SideSheet
            open={showPluginForm && canGovern}
            title="New Custom Plugin"
            subtitle="Define a custom IDE or agent capability plugin."
            onClose={() => setShowPluginForm(false)}
          >
            <form className="cc-stack-md" onSubmit={(e) => void handleCreateCustomPlugin(e)}>
              <input
                aria-label="Plugin name"
                className="cc-input"
                placeholder="Plugin name (e.g. Strict Type & Lint Guard)"
                value={pluginName}
                onChange={(e) => setPluginName(e.target.value)}
                required
              />
              <input
                aria-label="Publisher"
                className="cc-input cc-mono"
                placeholder="publisher (default: custom)"
                value={pluginPublisher}
                onChange={(e) => setPluginPublisher(e.target.value)}
              />
              <select
                aria-label="Plugin category"
                className="cc-select"
                value={pluginCategory}
                onChange={(e) => setPluginCategory(e.target.value as InstalledPlugin['category'])}
              >
                <option value="devops">DevOps</option>
                <option value="language">Language</option>
                <option value="lint">Lint &amp; Format</option>
                <option value="testing">Testing</option>
                <option value="git">Git</option>
                <option value="security">Security</option>
                <option value="database">Database</option>
                <option value="api">API</option>
              </select>
              <input
                aria-label="Plugin capabilities"
                className="cc-input cc-mono"
                placeholder="Capabilities (comma-separated: lint, tests, audit)"
                value={pluginCaps}
                onChange={(e) => setPluginCaps(e.target.value)}
              />
              <textarea
                aria-label="Plugin description"
                className="cc-textarea"
                rows={3}
                placeholder="Describe what this plugin enables in the editor and agent workflows…"
                value={pluginDesc}
                onChange={(e) => setPluginDesc(e.target.value)}
              />
              <div className="kp-market-form-foot">
                <button type="button" className="cc-btn kp-touch-btn" onClick={() => setShowPluginForm(false)}>
                  Cancel
                </button>
                <button type="submit" className="cc-btn cc-btn-primary kp-touch-btn" disabled={busy || !pluginName.trim()}>
                  Create Plugin
                </button>
              </div>
            </form>
          </SideSheet>

          <SideSheet
            open={Boolean(detailPluginCurrent)}
            title={detailPluginCurrent?.name ?? 'Plugin'}
            subtitle={detailPluginCurrent ? `${detailPluginCurrent.publisher} · v${detailPluginCurrent.version} · ${detailPluginCurrent.category}` : undefined}
            onClose={() => setDetailPlugin(null)}
          >
            {detailPluginCurrent && (
              <div className="cc-stack-md">
                <div className="cc-row-item">
                  <div>
                    <div className="cc-row-title">State</div>
                    <div className="cc-row-meta">{detailPluginCurrent.enabled ? 'Enabled' : 'Disabled'}</div>
                  </div>
                  <StepStateBadge
                    status={detailPluginCurrent.enabled ? 'verified' : 'waiting'}
                    detail={detailPluginCurrent.enabled ? 'active' : 'paused'}
                  />
                </div>
                <div>
                  <div className="cc-row-title">Description</div>
                  <p className="cc-panel-sub">{detailPluginCurrent.description}</p>
                </div>
                <div>
                  <div className="cc-row-title">Capabilities</div>
                  <p className="cc-panel-sub cc-mono">
                    {detailPluginCurrent.capabilities.length > 0 ? detailPluginCurrent.capabilities.join(', ') : 'None declared'}
                  </p>
                </div>
                <div>
                  <div className="cc-row-title">Permissions</div>
                  <p className="cc-panel-sub">
                    Runs with the workspace permissions of the CLI that loads it. No plugin gets a secret
                    unless the CLI already has it.
                  </p>
                </div>
                {canGovern && (
                  <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                    <button
                      type="button"
                      className={detailPluginCurrent.enabled ? 'cc-btn' : 'cc-btn cc-btn-primary'}
                      disabled={busy}
                      onClick={() => void handleTogglePlugin(detailPluginCurrent)}
                    >
                      <Power size={12} />
                      {detailPluginCurrent.enabled ? 'Disable' : 'Enable'}
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-ghost"
                      disabled={busy}
                      onClick={() => void askUninstallPlugin(detailPluginCurrent)}
                    >
                      <Trash2 size={12} />
                      Remove
                    </button>
                  </div>
                )}
              </div>
            )}
          </SideSheet>

          {viewScope !== 'marketplace' && (
          <div>
            <div className="kp-market-section-title">
              Installed IDE Plugins ({filteredInstalledPlugins.length} · {enabledPluginCount} enabled)
            </div>
            <div className="kp-market-grid">
              {filteredInstalledPlugins.map((plg) => (
                <div key={plg.id} className="kp-market-card">
                  <div className="kp-market-card-head">
                    <div style={{ minWidth: 0 }}>
                      <div className="kp-market-card-name">{plg.name}</div>
                      <div className="kp-market-card-slug cc-mono">
                        {plg.publisher} · v{plg.version} · {plg.category} · {plg.enabled ? 'active' : 'paused'}
                      </div>
                    </div>
                  </div>
                  <p className="kp-market-card-desc">{plg.description}</p>
                  <div className="kp-market-card-foot">
                    <span className="cc-row-meta cc-mono" style={{ marginTop: 0 }}>
                      {plg.capabilities.slice(0, 3).join(', ')}
                    </span>
                    <div style={{ display: 'flex', gap: 4 }}>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        onClick={() => setDetailPlugin(plg)}
                      >
                        Details
                      </button>
                      {canGovern && (
                        <>
                          <button
                            type="button"
                            className={plg.enabled ? 'cc-btn cc-btn-sm' : 'cc-btn cc-btn-primary cc-btn-sm'}
                            disabled={busy}
                            onClick={() => void handleTogglePlugin(plg)}
                          >
                            <Power size={11} />
                            {plg.enabled ? 'Disable' : 'Enable'}
                          </button>
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm"
                            disabled={busy}
                            aria-label={`Uninstall ${plg.name}`}
                            onClick={() => void askUninstallPlugin(plg)}
                          >
                            <Trash2 size={11} />
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                </div>
              ))}
            </div>
          </div>
          )}

          {viewScope !== 'installed' && (
          <>
          <div>
            <div className="kp-market-section-title">Curated Developer Plugins</div>
            <div className="kp-market-grid">
              {filteredCuratedPlugins.map((item) => {
                const isInstalled = installedPluginSlugs.has(item.slug.toLowerCase());
                return (
                  <div key={item.slug} className="kp-market-card">
                    <div className="kp-market-card-head">
                      <div style={{ minWidth: 0 }}>
                        <div className="kp-market-card-name">{item.name}</div>
                        <div className="kp-market-card-slug cc-mono">
                          {item.publisher} · v{item.version} · {item.category}
                        </div>
                      </div>
                    </div>
                    <p className="kp-market-card-desc">{item.description}</p>
                    <div className="kp-market-card-foot">
                      <span className="cc-row-meta cc-mono" style={{ marginTop: 0 }}>
                        {item.capabilities.slice(0, 3).join(', ')}
                      </span>
                      <button
                        type="button"
                        className={isInstalled ? 'cc-btn cc-btn-sm' : 'cc-btn cc-btn-primary cc-btn-sm'}
                        disabled={busy || isInstalled || !canGovern}
                        onClick={() => ask(curatedPluginSummary(item), () => void handleInstallCuratedPlugin(item.slug, item.name))}
                      >
                        {isInstalled ? <Check size={12} /> : <Download size={12} />}
                        {isInstalled ? 'Installed' : 'Install'}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>

          <div>
            <div className="kp-market-inline-bar">
              <span className="kp-market-section-title" style={{ margin: 0 }}>
                OpenVSX Live Extension Registry
              </span>
              <button
                type="button"
                className="cc-btn cc-btn-sm"
                disabled={vsxLoading}
                onClick={() => void handleSearchOpenVsx()}
              >
                <Search size={12} />
                {vsxLoading ? 'Searching…' : 'Search OpenVSX'}
              </button>
            </div>
            {vsxNote && <div className="cc-row-meta">{vsxNote}</div>}
            {vsxEntries.length > 0 && (
              <div className="kp-market-grid" style={{ marginTop: 12 }}>
                {vsxEntries.map((ext) => (
                  <div key={`${ext.namespace}.${ext.name}`} className="kp-market-card">
                    <div className="kp-market-card-head">
                      <div style={{ minWidth: 0 }}>
                        <div className="kp-market-card-name">{ext.title || ext.name}</div>
                        <div className="kp-market-card-slug cc-mono">
                          {ext.namespace}.{ext.name} {ext.version ? `· v${ext.version}` : ''}
                        </div>
                      </div>
                    </div>
                    <p className="kp-market-card-desc">{ext.description || 'OpenVSX IDE Extension'}</p>
                    <div className="kp-market-card-foot">
                      <span className="cc-row-meta" style={{ marginTop: 0 }}>
                        OpenVSX community
                      </span>
                      <button
                        type="button"
                        className="cc-btn cc-btn-primary cc-btn-sm"
                        disabled={busy || !canGovern}
                        onClick={() => ask(extensionSummary(ext), () => void handleInstallVsxPlugin(ext))}
                      >
                        <Download size={12} />
                        Install
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
          </>
          )}
        </div>
      )}

      {/* TAB 5: GOVERNED TOOL POLICIES */}
      {resolvedTab === 'policies' && (
        <div className="kp-market-grid">
          {filteredCaps.map((cap) => (
            <div key={cap.id} className="kp-market-card">
              <div className="kp-market-card-head">
                <div style={{ minWidth: 0 }}>
                  <div className="kp-market-card-name">{cap.providerName}</div>
                  <div className="kp-market-card-slug cc-mono">
                    {cap.protocol} · {cap.status} · {cap.tools.length} tools
                  </div>
                </div>
              </div>
              <div className="cc-stack-sm" style={{ marginTop: 4 }}>
                {cap.tools.map((tool) => {
                  const mode: 'allow' | 'require_approval' | 'block' = !tool.allowedByPolicy
                    ? 'block'
                    : tool.requiresApproval
                      ? 'require_approval'
                      : 'allow';
                  return (
                    <div key={tool.name} className="kp-market-card-foot" style={{ paddingTop: 8 }}>
                      <div style={{ minWidth: 0 }}>
                        <div className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text)' }}>
                          {tool.name}
                        </div>
                        <div className="cc-row-meta" style={{ marginTop: 1 }}>
                          {tool.scope} · {tool.sideEffects} · {tool.riskLevel} risk
                        </div>
                      </div>
                      {canGovern && (
                        <select
                          aria-label={`Policy for ${cap.providerName} ${tool.name}`}
                          className="ag-inline-select"
                          value={mode}
                          disabled={busy}
                          onChange={(e) =>
                            void handleUpdateCapabilityToolPolicy(
                              cap,
                              tool.name,
                              e.target.value as 'allow' | 'require_approval' | 'block',
                            )
                          }
                        >
                          <option value="allow">Allow</option>
                          <option value="require_approval">Approval Gate</option>
                          <option value="block">Block</option>
                        </select>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          ))}
        </div>
      )}

      {question}
    </div>
  );
}
