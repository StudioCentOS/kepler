import { useMemo, useState, type FormEvent, type ReactElement } from 'react';
import { MandatePreview } from '../components/MandatePreview';
import {
  Bot,
  Check,
  Copy,
  Download,
  LayoutGrid,
  Play,
  Plug,
  Plus,
  Puzzle,
  Radio,
  Send,
  Sparkles,
  Square,
  Terminal,
  Trash2,
  Upload,
} from 'lucide-react';
import type {
  Agent,
  AgentProvider,
  AgentRun,
  AgentType,
  EngineeringVertical,
  MemoryEntry,
  ModelRoute,
  OrchestrationPlan,
  Project,
  Repository,
  Task,
} from '../../../../shared/commandCenter';
import { BUILTIN_DYNAMIC_MODELS } from '../../../../shared/storeCatalog';
import { humanStatus, toneForStatus } from '../agentManagerHelpers';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { agentRemoval } from '../installSummary';
import { AGENT_PROMPT_PRESETS, AGENT_TOOL_PRESETS } from '../components/AgentVerticalizerModal';
import { EmptyStateCard, StepStateBadge } from '../components/UiStates';
import type { MissionRuntimeBridge } from '../missionRuntimeTypes';
import { AgentsRunsView } from './AgentsRunsView';
import { AgentsWorkspace } from './AgentsWorkspace';
import { TeamsView } from './TeamsView';
import { VerticalsView } from './VerticalsView';

export type AgentsHubTab = 'now' | 'team' | 'market' | 'agents' | 'studio' | 'verticals' | 'runs' | 'herdr' | 'grid' | 'teams';

interface AgentsHubViewProps {
  /** The project open in the workspace: a new agent starts there. */
  focusedProjectId?: string;
  onAsk?: (projectId: string, verticalId: string, text: string) => void;
  onAddProject?: () => void;
  heading?: string;
  onOpenPlugins?: () => void;
  subtitle?: string;
  activeTab: AgentsHubTab;
  onTabChange: (tab: AgentsHubTab) => void;
  agents: Agent[];
  runs: AgentRun[];
  verticals: EngineeringVertical[];
  plans: OrchestrationPlan[];
  memoryEntries: MemoryEntry[];
  projects: Project[];
  repositories: Repository[];
  tasks: Task[];
  modelRoutes: ModelRoute[];
  runtime: MissionRuntimeBridge;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
}

export function AgentsHubView({
  focusedProjectId,
  onAsk = () => undefined,
  onAddProject = () => undefined,
  heading = 'Agents',
  onOpenPlugins,
  subtitle = 'Install what your project teams can use.',
  activeTab,
  onTabChange,
  agents,
  runs,
  verticals,
  plans,
  memoryEntries,
  projects,
  repositories,
  tasks,
  modelRoutes,
  runtime,
  onRefresh,
  onToast,
}: AgentsHubViewProps): ReactElement {
  const effectiveAgents = agents.length > 0 ? agents : runtime.herdrAgents;
  const activeRunCount = runs.filter(
    (r) => r.status === 'running' || r.status === 'queued' || r.status === 'awaiting_approval',
  ).length;
  const installedCliCount = runtime.herdrCatalog.filter((c) => c.binaryInstalledLocally).length;

  // Inline Agent Studio builder state
  const { ask, question } = useAsk();
  const [studioSearch, setStudioSearch] = useState('');
  const [studioEditingId, setStudioEditingId] = useState<string | null>(null);
  const [studioName, setStudioName] = useState('');
  const [studioType, setStudioType] = useState<AgentType>('coding');
  const [studioProvider, setStudioProvider] = useState<AgentProvider>('herdr');
  const [studioModel, setStudioModel] = useState('auto');
  const [studioCustomModel, setStudioCustomModel] = useState(false);
  const [studioVerticalId, setStudioVerticalId] = useState(verticals[0]?.id || '');
  const [studioProjectId, setStudioProjectId] = useState(focusedProjectId || projects[0]?.id || '');
  const [studioCliId, setStudioCliId] = useState(runtime.herdrCatalog[0]?.id || 'claude-code');
  const [studioPrompt, setStudioPrompt] = useState('');
  const approvedSkills = runtime.governorSkills.filter((skill) => skill.trustStatus === 'approved');
  const [studioSkills, setStudioSkills] = useState<string[]>([]);
  const [studioMcps, setStudioMcps] = useState<string[]>([]);
  const [studioPlugins, setStudioPlugins] = useState<string[]>([]);
  // An agent is given only what works.
  const usefulPlugins = runtime.storePlugins.filter((plugin) => !plugin.notConnected);
  const [studioTools, setStudioTools] = useState<string[]>(['git', 'shell', 'tests', 'mcp']);
  const [studioToolInput, setStudioToolInput] = useState('');
  const [studioMaxRuns, setStudioMaxRuns] = useState(3);
  const [studioMaxCost, setStudioMaxCost] = useState(10);
  const [studioSaving, setStudioSaving] = useState(false);
  const [studioShowYaml, setStudioShowYaml] = useState(false);
  const [studioYamlDraft, setStudioYamlDraft] = useState('');

  const dynamicModels = useMemo(
    () => [
      ...BUILTIN_DYNAMIC_MODELS.map((m) => ({ id: m.id, label: m.label })),
      ...modelRoutes
        .filter((r) => !BUILTIN_DYNAMIC_MODELS.some((b) => b.id === r.modelId))
        .map((r) => ({ id: r.modelId, label: `${r.name} (${r.modelId})` })),
    ],
    [modelRoutes],
  );

  // The chosen CLI's own models. Empty for a CLI that keeps its picker (opencode, cursor) or takes none.
  const cliModels = useMemo(
    () => runtime.herdrCatalog.find((c) => c.id === studioCliId)?.models ?? [],
    [runtime.herdrCatalog, studioCliId],
  );

  const filteredStudioAgents = useMemo(() => {
    const q = studioSearch.trim().toLowerCase();
    if (!q) return effectiveAgents;
    return effectiveAgents.filter((a) =>
      `${a.name} ${a.type} ${a.provider} ${a.model}`.toLowerCase().includes(q),
    );
  }, [effectiveAgents, studioSearch]);

  function resetStudioForm(): void {
    setStudioEditingId(null);
    setStudioName('');
    setStudioType('coding');
    setStudioProvider('herdr');
    setStudioModel('auto');
    setStudioCustomModel(false);
    setStudioVerticalId(verticals[0]?.id || '');
    setStudioProjectId(projects[0]?.id || '');
    setStudioCliId(runtime.herdrCatalog[0]?.id || 'claude-code');
    setStudioPrompt('');
    setStudioSkills([]);
    setStudioMcps([]);
    setStudioPlugins([]);
    setStudioTools(['git', 'shell', 'tests', 'mcp']);
    setStudioToolInput('');
    setStudioMaxRuns(3);
    setStudioMaxCost(10);
  }

  function loadAgentToStudio(agent: Agent, duplicate = false): void {
    setStudioEditingId(duplicate ? null : agent.id);
    setStudioName(duplicate ? `${agent.name} Copy` : agent.name);
    setStudioType(agent.type);
    setStudioProvider(agent.provider);
    const mdl = agent.model || 'auto';
    setStudioModel(mdl);
    setStudioCustomModel(!dynamicModels.some((o) => o.id === mdl));
    setStudioVerticalId(agent.assignedVerticalIds[0] || '');
    setStudioProjectId(agent.assignedProjectId || '');
    setStudioCliId(agent.preferredCliId || '');
    setStudioPrompt(agent.systemPrompt || '');
    setStudioSkills(agent.assignedSkillSlugs || []);
    setStudioMcps(agent.assignedMcpServerIds || []);
    setStudioPlugins(agent.assignedPluginIds || []);
    setStudioTools(agent.supportedTools?.length ? agent.supportedTools : ['git', 'shell', 'tests']);
    setStudioMaxRuns(agent.maxConcurrentRuns ?? 3);
    setStudioMaxCost(agent.maxCostPerRunUsd ?? 10);
  }

  function toggleChip(list: string[], value: string, setter: (next: string[]) => void): void {
    setter(list.includes(value) ? list.filter((v) => v !== value) : [...list, value]);
  }

  function addCustomStudioTool(): void {
    const clean = studioToolInput.trim().toLowerCase().replace(/[^a-z0-9_:-]+/g, '_');
    if (!clean) return;
    if (!studioTools.includes(clean)) setStudioTools([...studioTools, clean]);
    setStudioToolInput('');
  }

  async function handleSaveStudioAgent(launchNow: boolean): Promise<void> {
    const trimmed = studioName.trim();
    if (trimmed.length < 2) {
      onToast('Enter an agent name of at least 2 characters.');
      return;
    }
    setStudioSaving(true);
    try {
      let savedAgent: Agent;
      if (studioEditingId) {
        const res = await api.updateAgent(studioEditingId, {
          name: trimmed,
          model: studioModel.trim() || 'auto',
          systemPrompt: studioPrompt.trim(),
          assignedVerticalIds: studioVerticalId ? [studioVerticalId] : [],
          assignedSkillSlugs: studioSkills,
          assignedMcpServerIds: studioMcps,
          assignedPluginIds: studioPlugins,
          preferredCliId: studioCliId || undefined,
          maxConcurrentRuns: studioMaxRuns,
          maxCostPerRunUsd: studioMaxCost,
          supportedTools: studioTools,
          projectPermissions: studioProjectId ? [studioProjectId] : [],
        });
        savedAgent = res.agent;
        onToast(`Updated agent "${trimmed}".`);
      } else {
        const res = await api.registerAgent({
          name: trimmed,
          type: studioType,
          provider: studioProvider,
          model: studioModel.trim() || 'auto',
          systemPrompt: studioPrompt.trim() || undefined,
          assignedProjectId: studioProjectId || undefined,
          assignedVerticalIds: studioVerticalId ? [studioVerticalId] : [],
          assignedSkillSlugs: studioSkills,
          assignedMcpServerIds: studioMcps,
          assignedPluginIds: studioPlugins,
          preferredCliId: studioCliId || undefined,
          maxConcurrentRuns: studioMaxRuns,
          maxCostPerRunUsd: studioMaxCost,
          capabilities: [studioType, ...(studioVerticalId ? [studioVerticalId] : [])],
          supportedTools: studioTools,
        });
        savedAgent = res.agent;
        onToast(`Created custom agent "${trimmed}".`);
      }

      if (launchNow) {
        const spawnRes = await api.spawnHerdrSession({
          title: `${savedAgent.name} (${studioModel === 'auto' ? savedAgent.preferredCliId || 'default' : studioModel})`,
          cliId: savedAgent.preferredCliId || studioCliId || 'claude-code',
          model: studioModel && studioModel !== 'auto' ? studioModel : undefined,
          agentId: savedAgent.id,
          projectId: studioProjectId || undefined,
          verticalId: studioVerticalId || undefined,
          initialPrompt: studioPrompt.trim() || undefined,
        });
        runtime.onFocusHerdrSession(spawnRes.session);
      }

      await Promise.all([onRefresh(), runtime.onRefreshMission()]);
      if (!studioEditingId) resetStudioForm();
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to save custom agent');
    } finally {
      setStudioSaving(false);
    }
  }

  async function handleStudioDeleteAgent(agent: Agent): Promise<void> {
    setStudioSaving(true);
    try {
      await api.deleteAgent(agent.id);
      if (studioEditingId === agent.id) resetStudioForm();
      await Promise.all([onRefresh(), runtime.onRefreshMission()]);
      onToast(`Deleted agent "${agent.name}".`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete agent');
    } finally {
      setStudioSaving(false);
    }
  }

  async function handleStudioExportYaml(agent: Agent): Promise<void> {
    try {
      const res = await api.exportAgentYaml(agent.id);
      await navigator.clipboard?.writeText(res.yaml).catch(() => undefined);
      onToast(`Copied ${res.filename} manifest to clipboard.`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to export kepler.yaml');
    }
  }

  async function handleStudioImportYaml(): Promise<void> {
    if (!studioYamlDraft.trim()) return;
    setStudioSaving(true);
    try {
      const res = await api.importAgentYaml(studioYamlDraft);
      setStudioYamlDraft('');
      setStudioShowYaml(false);
      await Promise.all([onRefresh(), runtime.onRefreshMission()]);
      loadAgentToStudio(res.agent);
      onToast(`Imported agent "${res.agent.name}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Invalid kepler.yaml');
    } finally {
      setStudioSaving(false);
    }
  }

  const primaryTabs: ReadonlyArray<{ id: AgentsHubTab; label: string; count?: number }> = [
    { id: 'team', label: 'Teams' },
    { id: 'runs', label: 'Runs', count: activeRunCount },
    { id: 'studio', label: 'Studio' },
    { id: 'grid', label: 'Terminals', count: runtime.activePtyCount },
  ];
  const moreTabs: ReadonlyArray<{ id: AgentsHubTab; label: string }> = [
    { id: 'verticals', label: `Specialists (${verticals.length})` },
    { id: 'agents', label: `External agents (${effectiveAgents.length})` },
    { id: 'teams', label: 'Edit teams' },
    { id: 'herdr', label: `CLIs (${installedCliCount}/${runtime.herdrCatalog.length})` },
    { id: 'market', label: 'Market' },
  ];
  const inMore = moreTabs.some((tab) => tab.id === activeTab);

  const nav = (
    <div className="kp-agents-nav">
      {onOpenPlugins && (
        <button type="button" className="kp-ag-back-link" onClick={() => onOpenPlugins()}>
          Market
        </button>
      )}
      <div className="kp-ag-segmented" role="tablist" aria-label="Agent sections">
        {primaryTabs.map((tab) => {
          const selected = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={selected}
              className={`kp-ag-seg-btn ${selected ? 'active' : ''}`}
              onClick={() => onTabChange(tab.id)}
            >
              {tab.label}
              {typeof tab.count === 'number' && tab.count > 0 && <span className="cc-num"> {tab.count}</span>}
            </button>
          );
        })}
      </div>
      <select
        className="kp-agents-more"
        aria-label="More agent sections"
        value={inMore ? activeTab : ''}
        onChange={(event) => event.target.value && onTabChange(event.target.value as AgentsHubTab)}
      >
        <option value="">More</option>
        {moreTabs.map((tab) => (
          <option key={tab.id} value={tab.id}>{tab.label}</option>
        ))}
      </select>
    </div>
  );

  if (activeTab === 'team') {
    return (
      <AgentsWorkspace
        projects={projects}
        tasks={tasks}
        focusedProjectId={focusedProjectId}
        verticals={verticals}
        nav={nav}
        onAsk={onAsk}
        onChanged={() => void onRefresh()}
        onAddAgents={() => onOpenPlugins?.()}
      />
    );
  }

  return (
    <div className="cc-stack-md">
      <header className="kp-ag-cust-header">
        <div>
          <h1 className="kp-ag-cust-title">{heading}</h1>
          <p className="kp-ag-cust-subtitle">{subtitle}</p>
        </div>
        <div className="kp-view-actions">
          <button
            type="button"
            className="kp-ag-cust-add-btn"
            onClick={() => {
              resetStudioForm();
              onTabChange('studio');
            }}
          >
            <Plus size={13} aria-hidden="true" />
            <span>New Agent</span>
          </button>
          {runtime.canManage && (
            <button
              type="button"
              className="cc-btn cc-btn-primary cc-btn-sm"
              disabled={runtime.busy}
              onClick={() => {
                onTabChange('grid');
                void runtime.onSpawnParallelSquad();
              }}
            >
              <Play size={12} aria-hidden="true" />
              <span>Spawn Squad</span>
            </button>
          )}
        </div>
      </header>

      {nav}

      {activeTab === 'studio' && (
        <div className="kp-studio-shell">
          {/* Left column: Agent Roster + YAML Import */}
          <section className="cc-panel" aria-label="Custom Agent Roster">
            <div className="cc-panel-head">
              <div>
                <h2 className="cc-panel-title">Agent Personas ({filteredStudioAgents.length})</h2>
                <span className="cc-panel-sub">Select an agent to customize or start fresh</span>
              </div>
              <div style={{ display: 'inline-flex', gap: 8 }}>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  onClick={() => setStudioShowYaml((v) => !v)}
                >
                  <Upload size={12} />
                  <span>YAML</span>
                </button>
                <button
                  type="button"
                  className="cc-btn cc-btn-primary cc-btn-sm"
                  onClick={resetStudioForm}
                >
                  <Plus size={12} />
                  <span>New</span>
                </button>
              </div>
            </div>

            <div className="cc-panel-body cc-stack-sm">
              <input
                type="search"
                className="cc-input"
                aria-label="Filter agents"
                placeholder="Search agents by name, role, or model…"
                value={studioSearch}
                onChange={(e) => setStudioSearch(e.target.value)}
              />

              {studioShowYaml && (
                <div className="kp-ag-inline-drawer">
                  <textarea
                    className="cc-textarea cc-mono"
                    rows={4}
                    placeholder={'apiVersion: kepler.dev/v1\nkind: AgentPersona\nname: Security Reviewer\ntype: review\nmodel: auto'}
                    value={studioYamlDraft}
                    onChange={(e) => setStudioYamlDraft(e.target.value)}
                  />
                  <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
                    <button type="button" className="cc-btn cc-btn-sm" onClick={() => setStudioShowYaml(false)}>
                      Cancel
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-primary cc-btn-sm"
                      disabled={studioSaving || !studioYamlDraft.trim()}
                      onClick={() => void handleStudioImportYaml()}
                    >
                      Import kepler.yaml
                    </button>
                  </div>
                </div>
              )}

              <div className="kp-ag-item-stack">
                {filteredStudioAgents.map((agent) => (
                  <div
                    key={agent.id}
                    className={`kp-ag-agent-tile ${studioEditingId === agent.id ? 'live' : ''}`}
                  >
                    <div className="kp-ag-agent-tile-head">
                      <span className="kp-ag-tile-icon accent">
                        <Bot size={13} />
                      </span>
                      <button
                        type="button"
                        className="kp-ag-tile-body"
                        style={{ background: 'transparent', border: 0, textAlign: 'left', padding: 0, cursor: 'pointer' }}
                        onClick={() => loadAgentToStudio(agent)}
                      >
                        <div className="kp-ag-tile-top">
                          <strong className="kp-ag-truncate">{agent.name}</strong>
                          <span className="kp-ag-tile-model cc-mono">{agent.model || 'auto'}</span>
                        </div>
                        <div className="kp-ag-tile-sub kp-ag-truncate">
                          {agent.type} · {agent.assignedSkillSlugs?.length ?? 0} skills · {agent.assignedMcpServerIds?.length ?? 0} MCP · {agent.assignedPluginIds?.length ?? 0} plugins
                        </div>
                      </button>
                      <div className="kp-ag-tile-actions">
                        <button
                          type="button"
                          className="kp-ag-mini-btn"
                          title="Duplicate persona"
                          onClick={() => loadAgentToStudio(agent, true)}
                        >
                          <Copy size={11} />
                        </button>
                        <button
                          type="button"
                          className="kp-ag-mini-btn"
                          title="Copy kepler.yaml"
                          onClick={() => void handleStudioExportYaml(agent)}
                        >
                          <Download size={11} />
                        </button>
                        <button
                          type="button"
                          className="kp-ag-mini-btn"
                          title="Delete agent"
                          disabled={studioSaving}
                          onClick={() => ask(agentRemoval(agent.name), () => void handleStudioDeleteAgent(agent))}
                        >
                          <Trash2 size={11} />
                        </button>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </section>

          {/* Right column: Full Visual Agent Builder */}
          <form
            className="cc-panel"
            onSubmit={(e: FormEvent) => {
              e.preventDefault();
              void handleSaveStudioAgent(false);
            }}
          >
            <div className="cc-panel-head">
              <div>
                <h2 className="cc-panel-title">
                  {studioEditingId ? `Customize "${studioName}"` : 'Build Custom Agent'}
                </h2>
                <span className="cc-panel-sub">
                  Bind model routing, workspace scope, system prompt, skills, MCP servers, and plugins
                </span>
              </div>
              {studioEditingId && (
                <button type="button" className="cc-btn cc-btn-sm" onClick={resetStudioForm}>
                  Reset to New
                </button>
              )}
            </div>

            <div className="cc-panel-body cc-stack-md">
              <div className="kp-form-grid-2">
                <label className="kp-field">
                  <span>Agent Name</span>
                  <input
                    className="cc-input"
                    required
                    minLength={2}
                    placeholder="e.g. Full-Stack Architect"
                    value={studioName}
                    onChange={(e) => setStudioName(e.target.value)}
                  />
                </label>

                <div className="kp-field">
                  <span style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                    <span>Dynamic Model</span>
                    <button
                      type="button"
                      className="kp-ag-text-link"
                      onClick={() => setStudioCustomModel((v) => !v)}
                    >
                      {studioCustomModel ? 'Model presets' : 'Custom model ID'}
                    </button>
                  </span>
                  {studioCustomModel ? (
                    <input
                      className="cc-input cc-mono"
                      placeholder="auto / gemini-4-hydrogen / claude-sonnet-4"
                      value={studioModel}
                      onChange={(e) => setStudioModel(e.target.value)}
                    />
                  ) : (
                    <select
                      className="cc-select"
                      value={studioModel}
                      onChange={(e) => setStudioModel(e.target.value)}
                    >
                      {cliModels.length > 0 ? (
                        <>
                          <option value="auto">auto (CLI default)</option>
                          {cliModels.map((m) => (
                            <option key={m} value={m}>
                              {m}
                            </option>
                          ))}
                        </>
                      ) : (
                        dynamicModels.map((opt) => (
                          <option key={opt.id} value={opt.id}>
                            {opt.label}
                          </option>
                        ))
                      )}
                    </select>
                  )}
                  {cliModels.length > 0 && (
                    <span className="cc-panel-sub" style={{ fontSize: 'var(--cc-fs-xs)' }}>
                      Models {studioCliId} accepts on its own command line.
                    </span>
                  )}
                </div>
              </div>

              <div className="kp-form-grid-3">
                <label className="kp-field">
                  <span>Role</span>
                  <select
                    className="cc-select"
                    value={studioType}
                    disabled={Boolean(studioEditingId)}
                    onChange={(e) => setStudioType(e.target.value as AgentType)}
                  >
                    <option value="coding">Coding Specialist</option>
                    <option value="devops">DevOps &amp; CI/CD</option>
                    <option value="review">Security &amp; Review</option>
                    <option value="orchestrator">Orchestrator</option>
                    <option value="mcp">MCP Tool Runner</option>
                  </select>
                </label>

                <label className="kp-field">
                  <span>Execution Provider</span>
                  <select
                    className="cc-select"
                    value={studioProvider}
                    disabled={Boolean(studioEditingId)}
                    onChange={(e) => setStudioProvider(e.target.value as AgentProvider)}
                  >
                    <option value="herdr">Herdr Fabric</option>
                    <option value="claude_code">Claude Code</option>
                    <option value="codex">Codex CLI</option>
                    <option value="openhands">OpenHands</option>
                    <option value="mcp">MCP Agent</option>
                  </select>
                </label>

                <label className="kp-field">
                  <span>Preferred CLI</span>
                  <select
                    className="cc-select cc-mono"
                    value={studioCliId}
                    onChange={(e) => {
                      setStudioCliId(e.target.value);
                      // A model from the previous CLI does not exist on this one.
                      setStudioModel('auto');
                    }}
                  >
                    <option value="">Inherit Vertical</option>
                    {runtime.herdrCatalog.map((cli) => (
                      <option key={cli.id} value={cli.id}>
                        {cli.name}
                      </option>
                    ))}
                  </select>
                </label>
              </div>

              <div className="kp-form-grid-2">
                <label className="kp-field">
                  <span>Vertical Domain</span>
                  <select
                    className="cc-select"
                    value={studioVerticalId}
                    onChange={(e) => setStudioVerticalId(e.target.value)}
                  >
                    <option value="">Generalist</option>
                    {verticals.map((v) => (
                      <option key={v.id} value={v.id}>
                        {v.code} · {v.name}
                      </option>
                    ))}
                  </select>
                </label>

                <label className="kp-field">
                  <span>Workspace Project Scope</span>
                  <select
                    className="cc-select"
                    value={studioProjectId}
                    onChange={(e) => setStudioProjectId(e.target.value)}
                  >
                    <option value="">All Projects</option>
                    {projects.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name} ({p.key})
                      </option>
                    ))}
                  </select>
                </label>
              </div>

              <div className="kp-field">
                <span style={{ display: 'flex', justifyContent: 'space-between', flexWrap: 'wrap', gap: 8 }}>
                  <span>System Instructions &amp; Guardrails</span>
                  <span style={{ display: 'inline-flex', gap: 8, flexWrap: 'wrap' }}>
                    {AGENT_PROMPT_PRESETS.map((preset) => (
                      <button
                        key={preset.id}
                        type="button"
                        className="kp-ag-text-link"
                        onClick={() => setStudioPrompt(preset.prompt)}
                      >
                        + {preset.label}
                      </button>
                    ))}
                  </span>
                </span>
                <textarea
                  className="cc-textarea"
                  rows={3}
                  placeholder="Custom system prompt, safety boundaries, and Brain integration guidelines…"
                  value={studioPrompt}
                  onChange={(e) => setStudioPrompt(e.target.value)}
                />
              </div>

              {/* Tools & Capabilities */}
              <div className="kp-field">
                <span>Capabilities &amp; Tools ({studioTools.length})</span>
                <div className="kp-studio-pick-grid">
                  {Array.from(new Set([...AGENT_TOOL_PRESETS, ...studioTools])).map((tool) => {
                    const active = studioTools.includes(tool);
                    return (
                      <button
                        key={tool}
                        type="button"
                        className={`kp-toggle-chip cc-mono${active ? ' active' : ''}`}
                        onClick={() => toggleChip(studioTools, tool, setStudioTools)}
                      >
                        {tool}
                      </button>
                    );
                  })}
                </div>
                <div className="kp-inline-form" style={{ marginTop: 4 }}>
                  <input
                    className="cc-input cc-mono"
                    placeholder="Add custom tool tag…"
                    value={studioToolInput}
                    onChange={(e) => setStudioToolInput(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') {
                        e.preventDefault();
                        addCustomStudioTool();
                      }
                    }}
                  />
                  <button type="button" className="cc-btn cc-btn-sm" onClick={addCustomStudioTool}>
                    <Plus size={12} /> Add
                  </button>
                </div>
              </div>

              {/* Skills / MCPs / Plugins assignment */}
              {approvedSkills.length > 0 && (
                <div className="kp-field">
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                    <Sparkles size={11} style={{ color: 'var(--cc-accent)' }} />
                    Skills ({studioSkills.length})
                  </span>
                  <div className="kp-studio-pick-grid">
                    {approvedSkills.map((sk) => {
                      const active = studioSkills.includes(sk.slug);
                      return (
                        <button
                          key={sk.id}
                          type="button"
                          className={`kp-toggle-chip${active ? ' active' : ''}`}
                          onClick={() => toggleChip(studioSkills, sk.slug, setStudioSkills)}
                        >
                          {sk.name}
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              {runtime.storeMcpServers.length > 0 && (
                <div className="kp-field">
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                    <Plug size={11} style={{ color: 'var(--kp-blue-bright)' }} />
                    MCP Servers ({studioMcps.length})
                  </span>
                  <div className="kp-studio-pick-grid">
                    {runtime.storeMcpServers.map((srv) => {
                      const active = studioMcps.includes(srv.id);
                      return (
                        <button
                          key={srv.id}
                          type="button"
                          className={`kp-toggle-chip${active ? ' active' : ''}`}
                          onClick={() => toggleChip(studioMcps, srv.id, setStudioMcps)}
                        >
                          {srv.name}
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              {usefulPlugins.length > 0 && (
                <div className="kp-field">
                  <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                    <Puzzle size={11} style={{ color: 'var(--cc-accent)' }} />
                    Plugins ({studioPlugins.length})
                  </span>
                  <div className="kp-studio-pick-grid">
                    {usefulPlugins.map((plg) => {
                      const active = studioPlugins.includes(plg.id);
                      return (
                        <button
                          key={plg.id}
                          type="button"
                          className={`kp-toggle-chip${active ? ' active' : ''}`}
                          onClick={() => toggleChip(studioPlugins, plg.id, setStudioPlugins)}
                        >
                          {plg.name}
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              <div className="kp-form-grid-2">
                <label className="kp-field">
                  <span>Max Concurrent Runs</span>
                  <input
                    type="number"
                    className="cc-input cc-mono"
                    min={1}
                    max={20}
                    value={studioMaxRuns}
                    onChange={(e) => setStudioMaxRuns(Math.max(1, Number(e.target.value) || 1))}
                  />
                </label>
                <label className="kp-field">
                  <span>Max Cost / Run (USD)</span>
                  <input
                    type="number"
                    step="0.5"
                    className="cc-input cc-mono"
                    min={0.25}
                    max={200}
                    value={studioMaxCost}
                    onChange={(e) => setStudioMaxCost(Math.max(0.25, Number(e.target.value) || 1))}
                  />
                </label>
              </div>

              <p className="cc-row-meta">This agent is used when you launch it in a terminal pane. To put agents in a project team, use the Market tab.</p>
              <MandatePreview
                input={{
                  name: studioName,
                  project: projects.find((project) => project.id === studioProjectId)?.name,
                  vertical: verticals.find((vertical) => vertical.id === studioVerticalId),
                  model: studioModel,
                  tools: studioTools,
                  skills: studioSkills.map((slug) => runtime.governorSkills.find((skill) => skill.slug === slug)?.name ?? slug),
                  mcps: studioMcps.map((id) => runtime.storeMcpServers.find((server) => server.id === id)?.name ?? id),
                  plugins: studioPlugins.map((id) => runtime.storePlugins.find((plugin) => plugin.id === id)?.name ?? id),
                  maxRuns: studioMaxRuns,
                  maxCostUsd: studioMaxCost,
                  instructions: studioPrompt,
                }}
              />

              <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap', paddingTop: 8 }}>
                <button
                  type="submit"
                  className="cc-btn cc-btn-sm"
                  disabled={studioSaving || studioName.trim().length < 2}
                >
                  <Check size={13} />
                  <span>{studioSaving ? 'Saving…' : studioEditingId ? 'Save Changes' : 'Save Agent'}</span>
                </button>
                <button
                  type="button"
                  className="cc-btn cc-btn-primary cc-btn-sm"
                  disabled={studioSaving || studioName.trim().length < 2 || !runtime.canManage}
                  onClick={() => void handleSaveStudioAgent(true)}
                >
                  <Play size={13} />
                  <span>{studioEditingId ? 'Save & Launch Pane' : 'Create & Launch Pane'}</span>
                </button>
              </div>
            </div>
          </form>
        </div>
      )}

      {activeTab === 'agents' && (
        <AgentsRunsView
          mode="agents"
          hideHeader
          agents={effectiveAgents}
          runs={runs}
          projects={projects}
          repositories={repositories}
          tasks={tasks}
          verticals={verticals}
          onRefresh={onRefresh}
          onToast={onToast}
        />
      )}

      {activeTab === 'market' && (
        <button type="button" className="kp-gold-cta" onClick={() => onOpenPlugins?.()}>Open the Market</button>
      )}

      {activeTab === 'teams' && (
        <TeamsView projects={projects} agents={effectiveAgents} />
      )}

      {activeTab === 'verticals' && (
        <VerticalsView
          hideHeader
          verticals={verticals}
          agents={effectiveAgents}
          tasks={tasks}
          plans={plans}
          memoryEntries={memoryEntries}
          repositories={repositories}
          modelRoutes={modelRoutes}
          onRefresh={onRefresh}
          onToast={onToast}
        />
      )}

      {activeTab === 'runs' && (
        <AgentsRunsView
          mode="runs"
          hideHeader
          agents={effectiveAgents}
          runs={runs}
          projects={projects}
          repositories={repositories}
          tasks={tasks}
          verticals={verticals}
          onRefresh={onRefresh}
          onToast={onToast}
        />
      )}

      {activeTab === 'herdr' && (
        <div className="cc-stack-md">
          {runtime.herdrRuntime && (
            <section className="cc-panel">
              <div className="cc-panel-head">
                <div>
                  <h2 className="cc-panel-title">Herdr Multi-CLI Execution Fabric</h2>
                  <span className="cc-panel-sub">
                    {runtime.herdrRuntime.totalCatalogClis ?? 'The'} coding CLI runtimes cleanly decoupled from Central Brain, Governor, and EROS Policy Engine
                  </span>
                </div>
                <StepStateBadge
                  status={runtime.herdrRuntime.installed ? 'verified' : 'waiting_machine'}
                  detail={
                    runtime.herdrRuntime.installed
                      ? `Installed (${runtime.herdrRuntime.version || 'socket'})`
                      : 'Herdr binary not installed on host'
                  }
                />
              </div>
              <div className="cc-panel-body cc-stack-sm">
                <div style={{ fontSize: 'var(--cc-fs-sm)', color: 'var(--cc-text-2)' }}>{runtime.herdrRuntime.detail}</div>
                <div style={{ fontSize: 'var(--cc-fs-sm)', color: 'var(--cc-text-2)' }}>
                  {runtime.herdrRuntime.persistenceSemantics}
                </div>
                {runtime.herdrRuntime.remediationHint && (
                  <div className="cc-row-meta">Setup: {runtime.herdrRuntime.remediationHint}</div>
                )}
              </div>
            </section>
          )}

          <section className="cc-panel">
            <div className="cc-panel-head" style={{ flexWrap: 'wrap', gap: 12 }}>
              <div>
                <h2 className="cc-panel-title">Brain Plan to Multi-CLI Router</h2>
                <span className="cc-panel-sub">
                  Routes each vertical step to its assigned Herdr CLI engine in parallel
                </span>
              </div>
              <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', alignItems: 'center' }}>
                <select
                  aria-label="Select Brain plan to route to Herdr CLIs"
                  className="cc-select"
                  style={{ maxWidth: 240 }}
                  value={runtime.selectedPlanIdForRoute}
                  onChange={(e) => runtime.setSelectedPlanIdForRoute(e.target.value)}
                >
                  {plans.length === 0 ? (
                    <option value="">No Brain plans yet</option>
                  ) : (
                    plans.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.id} · {p.objective.slice(0, 36)}
                      </option>
                    ))
                  )}
                </select>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  disabled={runtime.busy || !runtime.selectedPlanIdForRoute}
                  onClick={() => void runtime.onRoutePlanToHerdr(runtime.selectedPlanIdForRoute, false)}
                >
                  Preview Routing
                </button>
                <button
                  type="button"
                  className="cc-btn cc-btn-primary cc-btn-sm"
                  disabled={runtime.busy || !runtime.selectedPlanIdForRoute || !runtime.canManage}
                  onClick={() => void runtime.onRoutePlanToHerdr(runtime.selectedPlanIdForRoute, true)}
                >
                  <Play size={12} aria-hidden="true" />
                  <span>Spawn Parallel Panes</span>
                </button>
              </div>
            </div>
            {runtime.planRoutingPreview.length > 0 && (
              <div className="cc-row-list">
                {runtime.planRoutingPreview.map((r) => (
                  <div key={r.stepId} className="cc-row-item">
                    <div>
                      <div className="cc-row-title">
                        <strong>{r.verticalId}</strong> → <code className="cc-mono">{r.recommendedCliName}</code>
                      </div>
                      <div className="cc-row-meta">
                        {r.stepTitle} — {r.rationale}
                      </div>
                    </div>
                    <StepStateBadge
                      status={r.supportTier === 'full_session_resume' ? 'verified' : 'waiting_machine'}
                      detail={r.supportTier === 'full_session_resume' ? 'Session Resume' : 'Terminal State'}
                    />
                  </div>
                ))}
              </div>
            )}
          </section>

          <div className="ag-parallel-grid">
            {runtime.herdrCatalog.map((cli) => {
              const isRegistered = runtime.herdrAgents.some((a) => a.model === cli.id);
              return (
                <div key={cli.id} className="cc-panel">
                  <div className="cc-panel-body cc-stack-sm">
                    <div className="ag-inspector-row">
                      <strong style={{ fontSize: 'var(--cc-fs-sm)' }}>{cli.name}</strong>
                      <StepStateBadge
                        status={cli.supportsSessionResume ? 'verified' : 'waiting_machine'}
                        detail={cli.supportsSessionResume ? 'Session Resume' : 'Terminal State'}
                      />
                    </div>
                    <div className="cc-row-meta">
                      Binary <code className="cc-mono">{cli.binary}</code> ·{' '}
                      {cli.binaryInstalledLocally ? `Detected (${cli.localVersion || 'ok'})` : 'Not in PATH'}
                    </div>
                    <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>{cli.notes}</div>
                    <div className="ag-inspector-row" style={{ marginTop: 'auto', paddingTop: 8 }}>
                      <span className="cc-row-meta cc-mono">{cli.recommendedVerticalIds.slice(0, 2).join(', ')}</span>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        disabled={runtime.busy || !runtime.canManage}
                        onClick={() => void runtime.onRegisterHerdrCli(cli.id)}
                      >
                        {isRegistered ? 'Registered' : 'Register Agent'}
                      </button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      )}

      {activeTab === 'grid' && (
        <div className="cc-stack-md">
          {runtime.canManage && (
            <section className="cc-panel">
              <div className="cc-panel-head">
                <div>
                  <h2 className="cc-panel-title">Parallel Multi-Agent Grid</h2>
                  <span className="cc-panel-sub">
                    Concurrent specialist vertical agents running in persistent Herdr CLI terminals
                  </span>
                </div>
                {runtime.activePtyCount > 0 && (
                  <button
                    type="button"
                    className="cc-btn cc-btn-danger cc-btn-sm"
                    disabled={runtime.busy}
                    onClick={() => void runtime.onStopAllPanes()}
                  >
                    <Square size={11} aria-hidden="true" />
                    <span className="cc-num">Stop All ({runtime.activePtyCount})</span>
                  </button>
                )}
              </div>
              <div className="cc-panel-body cc-stack-sm">
                <form className="ag-grid-form" onSubmit={(e) => void runtime.onSpawnCustomGridPane(e)}>
                  <select
                    aria-label="Vertical for new parallel pane"
                    className="ag-inline-select"
                    value={runtime.gridVerticalId}
                    onChange={(e) => {
                      runtime.setGridVerticalId(e.target.value);
                      const bound = runtime.verticalCliBindings[e.target.value];
                      if (bound) runtime.setGridCliId(bound);
                    }}
                  >
                    {verticals.map((v) => (
                      <option key={v.id} value={v.id}>
                        {v.code} · {v.name}
                      </option>
                    ))}
                  </select>
                  <select
                    aria-label="Herdr CLI for new parallel pane"
                    className="ag-inline-select cc-mono"
                    value={runtime.gridCliId}
                    onChange={(e) => {
                      runtime.setGridCliId(e.target.value);
                      // The model belongs to the CLI: a pick from the previous CLI does not carry over.
                      runtime.setGridModel('');
                    }}
                  >
                    {runtime.herdrCatalog.map((cli) => (
                      <option key={cli.id} value={cli.id}>
                        {cli.name}
                      </option>
                    ))}
                  </select>
                  {(() => {
                    const models = runtime.herdrCatalog.find((c) => c.id === runtime.gridCliId)?.models ?? [];
                    if (models.length === 0) return null;
                    return (
                      <select
                        aria-label="Model for the chosen Herdr CLI"
                        className="ag-inline-select cc-mono"
                        value={runtime.gridModel || models[0]}
                        onChange={(e) => runtime.setGridModel(e.target.value)}
                      >
                        {models.map((m) => (
                          <option key={m} value={m}>
                            {m}
                          </option>
                        ))}
                      </select>
                    );
                  })()}
                  <input
                    aria-label="Initial prompt for new agent pane"
                    className="cc-input"
                    style={{ flex: 1, minWidth: 180, fontSize: 'var(--cc-fs-xs)' }}
                    placeholder="Optional initial prompt for this specialist pane..."
                    value={runtime.gridPrompt}
                    onChange={(e) => runtime.setGridPrompt(e.target.value)}
                  />
                  <button type="submit" className="cc-btn cc-btn-sm" disabled={runtime.busy}>
                    <Plus size={12} aria-hidden="true" />
                    <span>Launch Pane</span>
                  </button>
                </form>

                {runtime.activePtyCount > 0 && (
                  <form className="ag-grid-form" onSubmit={(e) => void runtime.onBroadcastAllPanes(e)}>
                    <span className="ag-mission-sub cc-num" style={{ display: 'inline-flex', alignItems: 'center', gap: 4, flexShrink: 0 }}>
                      <Radio size={12} aria-hidden="true" style={{ color: 'var(--cc-accent)' }} />
                      Broadcast ({runtime.activePtyCount})
                    </span>
                    <input
                      aria-label="Broadcast prompt to all active Herdr panes"
                      className="cc-input"
                      style={{ flex: 1, fontSize: 'var(--cc-fs-xs)' }}
                      placeholder="Send a coordinated instruction to all active agent panes..."
                      value={runtime.broadcastText}
                      onChange={(e) => runtime.setBroadcastText(e.target.value)}
                    />
                    <button
                      type="submit"
                      className="cc-btn cc-btn-primary cc-btn-sm"
                      disabled={runtime.busy || !runtime.broadcastText.trim()}
                    >
                      <Send size={11} aria-hidden="true" />
                      <span>Broadcast</span>
                    </button>
                  </form>
                )}
              </div>
            </section>
          )}

          {runtime.herdrSessions.length === 0 ? (
            <EmptyStateCard
              icon={<LayoutGrid size={18} />}
              title="No parallel CLI agents running yet"
              description="Spawn the 3-Agent Squad or launch a custom specialist pane above to run multiple Herdr CLIs side-by-side."
              actionLabel={runtime.canManage ? 'Spawn 3-Agent Squad' : undefined}
              onAction={runtime.canManage ? () => void runtime.onSpawnParallelSquad() : undefined}
            />
          ) : (
            <div className="ag-parallel-grid">
              {runtime.herdrSessions.map((sess) => {
                const v = verticals.find((item) => item.id === sess.verticalId);
                const tail = sess.terminalBuffer.slice(-5);
                return (
                  <div key={sess.id} className="ag-agent-tile">
                    <div className="ag-agent-tile-head">
                      <div style={{ minWidth: 0 }}>
                        <div className="ag-mission-title">
                          {sess.title || (v ? `${v.code} · ${v.name}` : sess.verticalId || 'Vertical Agent')}
                        </div>
                        <div className="ag-mission-sub cc-mono">
                          {sess.cliName} · {sess.paneId} ·{' '}
                          {sess.projectId ? `project ${sess.projectId.slice(0, 8)}` : 'unassigned'}
                          {sess.lastHeartbeatAt ? ` · beat ${new Date(sess.lastHeartbeatAt).toLocaleTimeString()}` : ''}
                        </div>
                      </div>
                      <span className={`ag-status ${toneForStatus(sess.state)}`}>
                        {humanStatus(sess.state)}
                      </span>
                    </div>

                    <div className="ag-agent-tile-term">
                      {tail.map((line, idx) => (
                        <div key={idx} className={`cc-herdr-line-${line.stream}`}>
                          {line.text}
                        </div>
                      ))}
                    </div>

                    {runtime.canManage && sess.state !== 'stopped' && (
                      <form
                        className="ag-tile-input-row"
                        onSubmit={(e) => void runtime.onSendTilePrompt(e, sess)}
                      >
                        <input
                          aria-label={`Send command to ${sess.paneId}`}
                          className="ag-tile-input"
                          placeholder={`Steer ${sess.cliName}...`}
                          value={runtime.tileInputs[sess.id] || ''}
                          onChange={(e) =>
                            runtime.setTileInputs((prev) => ({ ...prev, [sess.id]: e.target.value }))
                          }
                        />
                        <button
                          type="submit"
                          className="cc-btn cc-btn-sm"
                          disabled={runtime.busy || !(runtime.tileInputs[sess.id] || '').trim()}
                          aria-label={`Dispatch to ${sess.paneId}`}
                        >
                          <Send size={10} aria-hidden="true" />
                        </button>
                      </form>
                    )}

                    <div className="ag-agent-tile-foot">
                      <div style={{ display: 'flex', gap: 8 }}>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          onClick={() => runtime.onFocusGridSession(sess)}
                        >
                          Focus
                        </button>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          disabled={runtime.busy}
                          onClick={() => void runtime.onCollectEvidence(sess)}
                        >
                          Evidence
                        </button>
                      </div>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        disabled={runtime.busy || sess.state === 'stopped'}
                        onClick={() => void runtime.onStopSession(sess.id)}
                      >
                        <Square size={10} aria-hidden="true" />
                        <span>Stop</span>
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}
      {question}
    </div>
  );
}
