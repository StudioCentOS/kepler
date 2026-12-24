import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { useModalFocus } from '../modalFocus';
import { MandatePreview } from './MandatePreview';
import {
  Bot,
  Check,
  Copy,
  Download,
  Layers,
  Play,
  Plus,
  Plug,
  Puzzle,
  Sparkles,
  Terminal,
  Trash2,
  Upload,
  X,
} from 'lucide-react';
import type {
  Agent,
  AgentProvider,
  AgentSkill,
  AgentType,
  CapabilityRegistryEntry,
  EngineeringVertical,
  HerdrCliProfile,
  ModelRoute,
  Project,
} from '../../../../shared/commandCenter';
import {
  BUILTIN_DYNAMIC_MODELS,
  type InstalledMcpServer,
  type InstalledPlugin,
} from '../../../../shared/storeCatalog';
import { api } from '../apiClient';
import { useAsk } from './InstallConfirm';
import { agentRemoval, verticalRemoval } from '../installSummary';

export type AgentStudioMode = 'agent' | 'vertical';

export const AGENT_TOOL_PRESETS = [
  'git',
  'shell',
  'tests',
  'mcp',
  'browser',
  'files',
  'search',
  'worktree',
  'security_scan',
  'playwright',
] as const;

export const AGENT_PROMPT_PRESETS: Array<{ id: string; label: string; prompt: string }> = [
  {
    id: 'architect',
    label: 'Full-Stack Architect',
    prompt:
      'Design cohesive end-to-end features, respect project Brain invariants, keep modules cleanly typed, and verify every change with real tests.',
  },
  {
    id: 'security',
    label: 'Security & OWASP Auditor',
    prompt:
      'Audit all routes, auth checks, file paths, and external URLs against OWASP Top 10. Never leave secret material or unvalidated sinks in code.',
  },
  {
    id: 'qa',
    label: 'QA & Playwright Verifier',
    prompt:
      'Verify built surfaces against real runtime behavior, exercise interactive flows, check console/network output, and report concrete evidence.',
  },
  {
    id: 'database',
    label: 'Database & Migration Guard',
    prompt:
      'Protect schema integrity, prefer additive expand-contract migrations, verify index coverage, and enforce parameterized queries.',
  },
  {
    id: 'devops',
    label: 'DevOps & CI Healer',
    prompt:
      'Diagnose build and CI failures from logs, isolate minimal reproducible fixes, and leave pipelines green without bypassing safety checks.',
  },
];

export interface AgentVerticalizerModalProps {
  open: boolean;
  initialMode?: AgentStudioMode;
  projects: Project[];
  focusedProjectId: string | null;
  agents?: Agent[];
  verticals: EngineeringVertical[];
  verticalCliBindings?: Record<string, string>;
  skills?: AgentSkill[];
  capabilities?: CapabilityRegistryEntry[];
  mcpServers?: InstalledMcpServer[];
  plugins?: InstalledPlugin[];
  modelRoutes?: ModelRoute[];
  herdrCatalog: HerdrCliProfile[];
  canGovern: boolean;
  onClose: () => void;
  onAgentCreated: (agent: Agent, verticalId?: string, launchNow?: boolean) => Promise<void>;
  onVerticalCreated: (vertical: EngineeringVertical, boundCliId: string) => Promise<void>;
  onRefreshAll?: () => Promise<void>;
  onToast: (msg: string) => void;
}

export function AgentVerticalizerModal({
  open,
  initialMode = 'agent',
  projects,
  focusedProjectId,
  agents = [],
  verticals,
  verticalCliBindings = {},
  skills = [],
  capabilities = [],
  mcpServers = [],
  plugins = [],
  modelRoutes = [],
  herdrCatalog,
  canGovern,
  onClose,
  onAgentCreated,
  onVerticalCreated,
  onRefreshAll,
  onToast,
}: AgentVerticalizerModalProps): ReactElement | null {
  const { ask, question } = useAsk();
  const [mode, setMode] = useState<AgentStudioMode>(initialMode);
  const [submitting, setSubmitting] = useState(false);

  // Agent CRUD state (null = creating new)
  const [editingAgentId, setEditingAgentId] = useState<string | null>(null);
  const [agentName, setAgentName] = useState('');
  const [agentType, setAgentType] = useState<AgentType>('coding');
  const [agentProvider, setAgentProvider] = useState<AgentProvider>('herdr');
  const [agentModel, setAgentModel] = useState('auto');
  const [customModelMode, setCustomModelMode] = useState(false);
  const [agentVerticalId, setAgentVerticalId] = useState(verticals[1]?.id || verticals[0]?.id || '');
  const [agentProjectId, setAgentProjectId] = useState(focusedProjectId || projects[0]?.id || '');
  const [agentTools, setAgentTools] = useState('git, shell, tests, mcp');
  const [customToolDraft, setCustomToolDraft] = useState('');
  const [agentSystemPrompt, setAgentSystemPrompt] = useState('');
  const [agentSkills, setAgentSkills] = useState<string[]>([]);
  const [agentMcps, setAgentMcps] = useState<string[]>([]);
  const [agentPlugins, setAgentPlugins] = useState<string[]>([]);
  const [agentPreferredCliId, setAgentPreferredCliId] = useState('');
  const [agentMaxConcurrentRuns, setAgentMaxConcurrentRuns] = useState(3);
  const [agentMaxCostPerRunUsd, setAgentMaxCostPerRunUsd] = useState(10);
  const [launchAfterCreate, setLaunchAfterCreate] = useState(false);
  const [showYamlImport, setShowYamlImport] = useState(false);
  const [yamlDraft, setYamlDraft] = useState('');

  // Vertical CRUD state (null = creating new)
  const [editingVerticalId, setEditingVerticalId] = useState<string | null>(null);
  const [vertCode, setVertCode] = useState(`V${String(verticals.length + 1).padStart(2, '0')}`);
  const [vertName, setVertName] = useState('');
  const [vertMission, setVertMission] = useState('');
  const [vertInstructions, setVertInstructions] = useState(
    'Operate within workspace RBAC, verify changes with automated tests, and record architectural decisions in Central Brain.',
  );
  const [vertKeywords, setVertKeywords] = useState('api, service, refactor, tests');
  const [vertTools, setVertTools] = useState('herdr_shell, git_diff, test_runner');
  const [vertCliId, setVertCliId] = useState(herdrCatalog[0]?.id || 'claude-code');
  const [vertMaxRuns, setVertMaxRuns] = useState(3);
  const [vertMaxCost, setVertMaxCost] = useState(10);
  const [vertCanBlock, setVertCanBlock] = useState(false);
  const [vertSkills, setVertSkills] = useState<string[]>([]);
  const [vertMcps, setVertMcps] = useState<string[]>([]);
  const dialogRef = useModalFocus<HTMLDivElement>(open);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  if (!open) return null;

  const approvedSkills = skills.filter((s) => s.trustStatus === 'approved');
  const dynamicModelOptions = [
    ...BUILTIN_DYNAMIC_MODELS.map((m) => ({ id: m.id, label: m.label })),
    ...modelRoutes
      .filter((r) => !BUILTIN_DYNAMIC_MODELS.some((b) => b.id === r.modelId))
      .map((r) => ({ id: r.modelId, label: `${r.name} (${r.modelId})` })),
  ];
  const activeAgentToolList = agentTools
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);

  function toggleAgentTool(tool: string): void {
    const exists = activeAgentToolList.includes(tool);
    const next = exists
      ? activeAgentToolList.filter((t) => t !== tool)
      : [...activeAgentToolList, tool];
    setAgentTools(next.join(', '));
  }

  function addCustomTool(): void {
    const clean = customToolDraft.trim().toLowerCase().replace(/[^a-z0-9_:-]+/g, '_');
    if (!clean) return;
    if (!activeAgentToolList.includes(clean)) {
      setAgentTools([...activeAgentToolList, clean].join(', '));
    }
    setCustomToolDraft('');
  }

  function loadAgentIntoForm(agent: Agent, duplicate = false): void {
    setEditingAgentId(duplicate ? null : agent.id);
    setAgentName(duplicate ? `${agent.name} Copy` : agent.name);
    setAgentType(agent.type);
    setAgentProvider(agent.provider);
    const loadedModel = agent.model || 'auto';
    setAgentModel(loadedModel);
    setCustomModelMode(!dynamicModelOptions.some((o) => o.id === loadedModel));
    setAgentVerticalId(agent.assignedVerticalIds[0] || '');
    setAgentProjectId(agent.assignedProjectId || '');
    setAgentTools((agent.supportedTools || []).join(', '));
    setAgentSystemPrompt(agent.systemPrompt || '');
    setAgentSkills(agent.assignedSkillSlugs || []);
    setAgentMcps(agent.assignedMcpServerIds || []);
    setAgentPlugins(agent.assignedPluginIds || []);
    setAgentPreferredCliId(agent.preferredCliId || '');
    setAgentMaxConcurrentRuns(agent.maxConcurrentRuns ?? 3);
    setAgentMaxCostPerRunUsd(agent.maxCostPerRunUsd ?? 10);
    setLaunchAfterCreate(false);
  }

  function resetAgentForm(): void {
    setEditingAgentId(null);
    setAgentName('');
    setAgentType('coding');
    setAgentProvider('herdr');
    setAgentModel('auto');
    setCustomModelMode(false);
    setAgentVerticalId(verticals[1]?.id || verticals[0]?.id || '');
    setAgentProjectId(focusedProjectId || projects[0]?.id || '');
    setAgentTools('git, shell, tests, mcp');
    setCustomToolDraft('');
    setAgentSystemPrompt('');
    setAgentSkills([]);
    setAgentMcps([]);
    setAgentPlugins([]);
    setAgentPreferredCliId('');
    setAgentMaxConcurrentRuns(3);
    setAgentMaxCostPerRunUsd(10);
    setLaunchAfterCreate(false);
  }

  function loadVerticalIntoForm(v: EngineeringVertical): void {
    setEditingVerticalId(v.id);
    setVertCode(v.code);
    setVertName(v.name);
    setVertMission(v.mission);
    setVertInstructions(v.operatingInstructions || '');
    setVertKeywords((v.routingKeywords || []).join(', '));
    setVertTools((v.authorizedTools || []).join(', '));
    setVertCliId(verticalCliBindings[v.id] || herdrCatalog[0]?.id || 'claude-code');
    setVertMaxRuns(v.operationalLimits?.maxConcurrentRuns ?? 3);
    setVertMaxCost(v.operationalLimits?.maxCostPerRunUsd ?? 10);
    setVertCanBlock(Boolean(v.canBlockHighRisk));
    setVertSkills(v.assignedSkillSlugs || []);
    setVertMcps(v.assignedMcpServerIds || []);
  }

  function resetVerticalForm(): void {
    setEditingVerticalId(null);
    setVertCode(`V${String(verticals.length + 1).padStart(2, '0')}`);
    setVertName('');
    setVertMission('');
    setVertInstructions(
      'Operate within workspace RBAC, verify changes with automated tests, and record architectural decisions in Central Brain.',
    );
    setVertKeywords('api, service, refactor, tests');
    setVertTools('herdr_shell, git_diff, test_runner');
    setVertCliId(herdrCatalog[0]?.id || 'claude-code');
    setVertMaxRuns(3);
    setVertMaxCost(10);
    setVertCanBlock(false);
    setVertSkills([]);
    setVertMcps([]);
  }

  function toggleSelection(list: string[], value: string, setter: (next: string[]) => void): void {
    if (list.includes(value)) setter(list.filter((item) => item !== value));
    else setter([...list, value]);
  }

  async function handleSaveAgent(e: FormEvent): Promise<void> {
    e.preventDefault();
    const trimmed = agentName.trim();
    if (trimmed.length < 2) {
      onToast('Enter an agent name of at least 2 characters.');
      return;
    }
    setSubmitting(true);
    try {
      const tools = agentTools
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean);

      if (editingAgentId) {
        await api.updateAgent(editingAgentId, {
          name: trimmed,
          model: agentModel.trim() || 'auto',
          systemPrompt: agentSystemPrompt.trim(),
          assignedVerticalIds: agentVerticalId ? [agentVerticalId] : [],
          assignedSkillSlugs: agentSkills,
          assignedMcpServerIds: agentMcps,
          assignedPluginIds: agentPlugins,
          preferredCliId: agentPreferredCliId || undefined,
          maxConcurrentRuns: agentMaxConcurrentRuns,
          maxCostPerRunUsd: agentMaxCostPerRunUsd,
          supportedTools: tools,
          projectPermissions: agentProjectId ? [agentProjectId] : [],
        });
        await onRefreshAll?.();
        onToast(`Updated agent "${trimmed}" (${agentSkills.length} skills, ${agentMcps.length} MCP, ${agentPlugins.length} plugins).`);
        resetAgentForm();
        onClose();
      } else {
        const res = await api.registerAgent({
          name: trimmed,
          type: agentType,
          provider: agentProvider,
          model: agentModel.trim() || 'auto',
          systemPrompt: agentSystemPrompt.trim() || undefined,
          assignedProjectId: agentProjectId || undefined,
          assignedVerticalIds: agentVerticalId ? [agentVerticalId] : [],
          assignedSkillSlugs: agentSkills,
          assignedMcpServerIds: agentMcps,
          assignedPluginIds: agentPlugins,
          preferredCliId: agentPreferredCliId || undefined,
          maxConcurrentRuns: agentMaxConcurrentRuns,
          maxCostPerRunUsd: agentMaxCostPerRunUsd,
          capabilities: [agentType, ...(agentVerticalId ? [agentVerticalId] : [])],
          supportedTools: tools,
        });
        await onAgentCreated(res.agent, agentVerticalId || undefined, launchAfterCreate);
        resetAgentForm();
        onClose();
      }
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to save agent');
    } finally {
      setSubmitting(false);
    }
  }

  async function handleDeleteAgent(agent: Agent): Promise<void> {
    setSubmitting(true);
    try {
      await api.deleteAgent(agent.id);
      if (editingAgentId === agent.id) resetAgentForm();
      await onRefreshAll?.();
      onToast(`Deleted agent "${agent.name}".`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete agent');
    } finally {
      setSubmitting(false);
    }
  }

  async function handleExportAgentYaml(agent: Agent): Promise<void> {
    try {
      const res = await api.exportAgentYaml(agent.id);
      await navigator.clipboard?.writeText(res.yaml).catch(() => undefined);
      const blob = new Blob([res.yaml], { type: 'text/yaml;charset=utf-8' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = res.filename;
      a.click();
      URL.revokeObjectURL(url);
      onToast(`Exported ${res.filename} (also copied to clipboard).`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to export kepler.yaml');
    }
  }

  async function handleImportAgentYaml(): Promise<void> {
    if (!yamlDraft.trim()) return;
    setSubmitting(true);
    try {
      const res = await api.importAgentYaml(yamlDraft);
      setYamlDraft('');
      setShowYamlImport(false);
      await onRefreshAll?.();
      onToast(`Imported agent "${res.agent.name}" from kepler.yaml`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Invalid kepler.yaml manifest');
    } finally {
      setSubmitting(false);
    }
  }

  async function handleSaveVertical(e: FormEvent): Promise<void> {
    e.preventDefault();
    const trimmedName = vertName.trim();
    const trimmedMission = vertMission.trim();
    if (trimmedName.length < 2 || trimmedMission.length < 10) {
      onToast('Enter a vertical name and a mission description (at least 10 characters).');
      return;
    }
    setSubmitting(true);
    try {
      const payload = {
        name: trimmedName,
        mission: trimmedMission,
        operatingInstructions: vertInstructions.trim(),
        routingKeywords: vertKeywords
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        authorizedTools: vertTools
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        assignedSkillSlugs: vertSkills,
        assignedMcpServerIds: vertMcps,
        canBlockHighRisk: vertCanBlock,
        operationalLimits: {
          maxConcurrentRuns: vertMaxRuns,
          maxCostPerRunUsd: vertMaxCost,
          requireReviewOnDiff: true,
          allowProductionMutation: false,
        },
      };

      if (editingVerticalId) {
        await api.updateVertical(editingVerticalId, payload);
        if (vertCliId && canGovern) {
          try {
            await api.bindVerticalToHerdrCli(editingVerticalId, vertCliId);
          } catch {
            // Keep vertical update even if binding skipped
          }
        }
        await onRefreshAll?.();
        onToast(`Updated vertical ${vertCode} ${trimmedName} (${vertSkills.length} skills assigned).`);
        resetVerticalForm();
        onClose();
      } else {
        const res = await api.createVertical({
          code: vertCode.trim().toUpperCase() || undefined,
          ...payload,
        });
        if (vertSkills.length > 0 || vertMcps.length > 0) {
          try {
            await api.updateVertical(res.vertical.id, {
              assignedSkillSlugs: vertSkills,
              assignedMcpServerIds: vertMcps,
            });
          } catch {
            // Optional secondary sync
          }
        }
        if (vertCliId && canGovern) {
          try {
            await api.bindVerticalToHerdrCli(res.vertical.id, vertCliId);
          } catch {
            // Vertical still created; binding can be adjusted in sidebar.
          }
        }
        await onVerticalCreated(res.vertical, vertCliId);
        resetVerticalForm();
        onClose();
      }
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to save vertical');
    } finally {
      setSubmitting(false);
    }
  }

  async function handleDeleteVertical(v: EngineeringVertical): Promise<void> {
    if (v.isCore) {
      onToast('Core engineering verticals cannot be deleted; edit them instead.');
      return;
    }
    setSubmitting(true);
    try {
      await api.deleteVertical(v.id);
      if (editingVerticalId === v.id) resetVerticalForm();
      await onRefreshAll?.();
      onToast(`Deleted custom vertical ${v.code} ${v.name}.`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete vertical');
    } finally {
      setSubmitting(false);
    }
  }

  const editingVerticalObj = verticals.find((v) => v.id === editingVerticalId) ?? null;

  return (
    <div
      ref={dialogRef}
      className="kp-modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Agent and verticalization studio"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="kp-modal-panel kp-modal-wide">
        <header className="kp-modal-head">
          <div>
            <h2 className="kp-modal-title">Agent &amp; Verticalization Studio</h2>
            <p className="kp-modal-sub">
              Create, edit, duplicate, or delete specialized agents and verticals, and assign exact Skills &amp; MCP tools to each one.
            </p>
          </div>
          <button
            type="button"
            className="ag-icon-btn"
            aria-label="Close studio"
            onClick={onClose}
          >
            <X size={16} />
          </button>
        </header>

        <div className="kp-modal-tabs" role="tablist" aria-label="Studio mode">
          <button
            type="button"
            role="tab"
            aria-selected={mode === 'agent'}
            className={`kp-modal-tab ${mode === 'agent' ? 'active' : ''}`}
            onClick={() => setMode('agent')}
          >
            <Bot size={14} />
            <span>Custom Agents ({agents.length})</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === 'vertical'}
            className={`kp-modal-tab ${mode === 'vertical' ? 'active' : ''}`}
            onClick={() => setMode('vertical')}
          >
            <Layers size={14} />
            <span>Engineering Verticals ({verticals.length})</span>
          </button>
        </div>

        {mode === 'agent' ? (
          <form className="kp-modal-form" onSubmit={(e) => void handleSaveAgent(e)}>
            {/* Existing Custom Agents Selector Bar (Edit / Duplicate / Export YAML / Delete) */}
            <div className="kp-studio-roster">
              <div className="kp-studio-roster-head">
                <span>{agents.length > 0 ? 'Registered Agents — click to edit or export kepler.yaml' : 'Shareable Agent Personas (kepler.yaml)'}</span>
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 12 }}>
                  <button
                    type="button"
                    className="kp-ag-text-link"
                    onClick={() => setShowYamlImport((v) => !v)}
                  >
                    <Upload size={11} style={{ verticalAlign: 'middle' }} /> Import kepler.yaml
                  </button>
                  <button type="button" className="kp-ag-text-link" onClick={resetAgentForm}>
                    <Plus size={11} style={{ verticalAlign: 'middle' }} /> New Agent
                  </button>
                </div>
              </div>

              {showYamlImport && (
                <div className="kp-ag-inline-drawer" style={{ marginTop: 8 }}>
                  <textarea
                    className="cc-textarea cc-mono"
                    rows={5}
                    placeholder={'apiVersion: kepler.dev/v1\nkind: AgentPersona\nname: Security Reviewer\ntype: security\nmodel: gemini-4-hydrogen\nsystemPrompt: |\n  Review PR diffs for auth and injection safety.'}
                    value={yamlDraft}
                    onChange={(e) => setYamlDraft(e.target.value)}
                  />
                  <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
                    <button type="button" className="cc-btn cc-btn-sm" onClick={() => setShowYamlImport(false)}>
                      Cancel
                    </button>
                    <button
                      type="button"
                      className="kp-gold-cta"
                      style={{ fontSize: 'var(--cc-fs-xs)' }}
                      disabled={submitting || !yamlDraft.trim()}
                      onClick={() => void handleImportAgentYaml()}
                    >
                      <Upload size={11} />
                      <span>{submitting ? 'Importing…' : 'Import Persona'}</span>
                    </button>
                  </div>
                </div>
              )}

              {agents.length > 0 && (
                <div className="kp-studio-chip-row">
                  {agents.map((a) => (
                    <div
                      key={a.id}
                      className={`kp-studio-item${editingAgentId === a.id ? ' active' : ''}`}
                    >
                      <button
                        type="button"
                        className="kp-studio-item-main"
                        onClick={() => loadAgentIntoForm(a)}
                      >
                        <Bot size={11} style={{ color: 'var(--cc-accent)' }} />
                        <span>{a.name}</span>
                        {(a.assignedSkillSlugs?.length ?? 0) > 0 && (
                          <span className="cc-mono kp-ag-sec-pill">{a.assignedSkillSlugs!.length} sk</span>
                        )}
                      </button>
                      <button
                        type="button"
                        className="kp-ag-head-icon"
                        title={`Export ${a.name} as kepler.yaml`}
                        onClick={() => void handleExportAgentYaml(a)}
                      >
                        <Download size={11} />
                      </button>
                      <button
                        type="button"
                        className="kp-ag-head-icon"
                        title={`Duplicate ${a.name}`}
                        onClick={() => loadAgentIntoForm(a, true)}
                      >
                        <Copy size={11} />
                      </button>
                      <button
                        type="button"
                        className="kp-ag-head-icon"
                        title={`Delete ${a.name}`}
                        disabled={submitting}
                        onClick={() => ask(agentRemoval(a.name), () => void handleDeleteAgent(a))}
                      >
                        <Trash2 size={11} />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <div className="kp-form-grid-2">
              <label className="kp-field">
                <span>Agent Name</span>
                <input
                  className="cc-input"
                  required
                  minLength={2}
                  maxLength={100}
                  placeholder="e.g. Payments Refactor Agent"
                  value={agentName}
                  onChange={(e) => setAgentName(e.target.value)}
                />
              </label>

              <label className="kp-field">
                <span>Execution Provider</span>
                <select
                  className="cc-select"
                  value={agentProvider}
                  disabled={Boolean(editingAgentId)}
                  onChange={(e) => setAgentProvider(e.target.value as AgentProvider)}
                >
                  <option value="herdr">Herdr Centralized Fabric</option>
                  <option value="claude_code">Claude Code</option>
                  <option value="codex">OpenAI Codex CLI</option>
                  <option value="openhands">OpenHands Agent Server</option>
                  <option value="mcp">MCP Governed Agent</option>
                </select>
              </label>
            </div>

            <div className="kp-form-grid-2">
              <label className="kp-field">
                <span>Agent Role</span>
                <select
                  className="cc-select"
                  value={agentType}
                  disabled={Boolean(editingAgentId)}
                  onChange={(e) => setAgentType(e.target.value as AgentType)}
                >
                  <option value="coding">Coding Specialist</option>
                  <option value="devops">DevOps &amp; CI/CD</option>
                  <option value="review">Security &amp; Review</option>
                  <option value="orchestrator">Orchestrator</option>
                  <option value="mcp">MCP Tool Runner</option>
                </select>
              </label>

              <div className="kp-field">
                <span style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                  <span>Model Profile</span>
                  <button
                    type="button"
                    className="kp-ag-text-link"
                    onClick={() => setCustomModelMode((v) => !v)}
                  >
                    {customModelMode ? 'Preset list' : 'Custom model ID'}
                  </button>
                </span>
                {customModelMode ? (
                  <input
                    className="cc-input cc-mono"
                    placeholder="auto / gemini-4-hydrogen / claude-sonnet-4"
                    value={agentModel}
                    onChange={(e) => setAgentModel(e.target.value)}
                  />
                ) : (
                  <select
                    className="cc-select"
                    value={agentModel}
                    onChange={(e) => setAgentModel(e.target.value)}
                  >
                    {dynamicModelOptions.map((opt) => (
                      <option key={opt.id} value={opt.id}>
                        {opt.label}
                      </option>
                    ))}
                  </select>
                )}
              </div>
            </div>

            <div className="kp-form-grid-2">
              <label className="kp-field">
                <span>Assign to Vertical</span>
                <select
                  className="cc-select"
                  value={agentVerticalId}
                  onChange={(e) => setAgentVerticalId(e.target.value)}
                >
                  <option value="">Generalist (Unassigned)</option>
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
                  value={agentProjectId}
                  onChange={(e) => setAgentProjectId(e.target.value)}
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

            <div className="kp-form-grid-3">
              <label className="kp-field">
                <span>Default Herdr CLI</span>
                <select
                  className="cc-select cc-mono"
                  value={agentPreferredCliId}
                  onChange={(e) => setAgentPreferredCliId(e.target.value)}
                >
                  <option value="">Inherit from Vertical</option>
                  {herdrCatalog.map((cli) => (
                    <option key={cli.id} value={cli.id}>
                      {cli.name} ({cli.binary})
                    </option>
                  ))}
                </select>
              </label>

              <label className="kp-field">
                <span>Max Concurrent Runs</span>
                <input
                  className="cc-input cc-mono"
                  type="number"
                  min={1}
                  max={20}
                  value={agentMaxConcurrentRuns}
                  onChange={(e) => setAgentMaxConcurrentRuns(Math.max(1, Number(e.target.value) || 1))}
                />
              </label>

              <label className="kp-field">
                <span>Max Cost / Run (USD)</span>
                <input
                  className="cc-input cc-mono"
                  type="number"
                  step="0.5"
                  min={0.25}
                  max={200}
                  value={agentMaxCostPerRunUsd}
                  onChange={(e) => setAgentMaxCostPerRunUsd(Math.max(0.25, Number(e.target.value) || 1))}
                />
              </label>
            </div>

            <div className="kp-field">
              <span style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
                <span>Agent System Prompt &amp; Guardrails</span>
                <span style={{ display: 'inline-flex', gap: 8, flexWrap: 'wrap' }}>
                  {AGENT_PROMPT_PRESETS.map((preset) => (
                    <button
                      key={preset.id}
                      type="button"
                      className="kp-ag-text-link"
                      onClick={() => setAgentSystemPrompt(preset.prompt)}
                    >
                      + {preset.label}
                    </button>
                  ))}
                </span>
              </span>
              <textarea
                className="cc-textarea"
                rows={3}
                placeholder="Specialized persona instructions injected into Central Brain & Herdr sessions for this agent..."
                value={agentSystemPrompt}
                onChange={(e) => setAgentSystemPrompt(e.target.value)}
              />
            </div>

            {/* Per-Agent Skill Assignment Picker */}
            {approvedSkills.length > 0 && (
              <div className="kp-field">
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                  <Sparkles size={11} style={{ color: 'var(--cc-accent)' }} />
                  Assigned Skills ({agentSkills.length} selected)
                </span>
                <div className="kp-studio-pick-grid">
                  {approvedSkills.map((sk) => {
                    const active = agentSkills.includes(sk.slug);
                    return (
                      <button
                        key={sk.id}
                        type="button"
                        className={`kp-studio-pick-chip${active ? ' active' : ''}`}
                        onClick={() => toggleSelection(agentSkills, sk.slug, setAgentSkills)}
                      >
                        <span className="kp-ag-truncate">{sk.name}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            {/* Per-Agent MCP Server & Capability Assignment Picker */}
            {(mcpServers.length > 0 || capabilities.length > 0) && (
              <div className="kp-field">
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                  <Plug size={11} style={{ color: 'var(--kp-blue-bright)' }} />
                  Assigned MCP Servers ({agentMcps.length} selected)
                </span>
                <div className="kp-studio-pick-grid">
                  {mcpServers.map((srv) => {
                    const active = agentMcps.includes(srv.id);
                    return (
                      <button
                        key={srv.id}
                        type="button"
                        className={`kp-studio-pick-chip${active ? ' active' : ''}`}
                        onClick={() => toggleSelection(agentMcps, srv.id, setAgentMcps)}
                      >
                        <span className="kp-ag-truncate">{srv.name}</span>
                      </button>
                    );
                  })}
                  {mcpServers.length === 0 &&
                    capabilities.slice(0, 8).map((cap) => {
                      const active = agentMcps.includes(cap.id);
                      return (
                        <button
                          key={cap.id}
                          type="button"
                          className={`kp-studio-pick-chip${active ? ' active' : ''}`}
                          onClick={() => toggleSelection(agentMcps, cap.id, setAgentMcps)}
                        >
                          <span className="kp-ag-truncate">{cap.providerName}</span>
                        </button>
                      );
                    })}
                </div>
              </div>
            )}

            {/* Per-Agent IDE Plugins Assignment Picker */}
            {plugins.length > 0 && (
              <div className="kp-field">
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                  <Puzzle size={11} style={{ color: 'var(--cc-accent)' }} />
                  Assigned IDE Plugins ({agentPlugins.length} selected)
                </span>
                <div className="kp-studio-pick-grid">
                  {plugins.map((plg) => {
                    const active = agentPlugins.includes(plg.id);
                    return (
                      <button
                        key={plg.id}
                        type="button"
                        className={`kp-studio-pick-chip${active ? ' active' : ''}`}
                        onClick={() => toggleSelection(agentPlugins, plg.id, setAgentPlugins)}
                      >
                        <span className="kp-ag-truncate">{plg.name}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            <div className="kp-field">
              <span>Authorized Capabilities &amp; Tools ({activeAgentToolList.length} enabled)</span>
              <div className="kp-studio-pick-grid">
                {Array.from(new Set([...AGENT_TOOL_PRESETS, ...activeAgentToolList])).map((tool) => {
                  const active = activeAgentToolList.includes(tool);
                  return (
                    <button
                      key={tool}
                      type="button"
                      className={`kp-studio-pick-chip cc-mono${active ? ' active' : ''}`}
                      onClick={() => toggleAgentTool(tool)}
                    >
                      <span className="kp-ag-truncate">{tool}</span>
                    </button>
                  );
                })}
              </div>
              <div className="kp-inline-form" style={{ marginTop: 4 }}>
                <input
                  className="cc-input cc-mono"
                  placeholder="Add custom tool (e.g. docker, prisma, kubectl)…"
                  value={customToolDraft}
                  onChange={(e) => setCustomToolDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      addCustomTool();
                    }
                  }}
                />
                <button type="button" className="cc-btn cc-btn-sm" onClick={addCustomTool}>
                  <Plus size={12} /> Add
                </button>
              </div>
            </div>

            <MandatePreview
              input={{
                name: agentName,
                project: projects.find((project) => project.id === agentProjectId)?.name,
                vertical: verticals.find((vertical) => vertical.id === agentVerticalId),
                model: agentModel,
                tools: agentTools.split(','),
                skills: agentSkills.map((slug) => skills.find((skill) => skill.slug === slug)?.name ?? slug),
                mcps: agentMcps.map((id) => mcpServers.find((server) => server.id === id)?.name ?? id),
                plugins: agentPlugins.map((id) => plugins.find((plugin) => plugin.id === id)?.name ?? id),
                maxRuns: agentMaxConcurrentRuns,
                maxCostUsd: agentMaxCostPerRunUsd,
                instructions: agentSystemPrompt,
              }}
            />

            {!editingAgentId && (
              <label className="kp-check-line">
                <input
                  type="checkbox"
                  checked={launchAfterCreate}
                  onChange={(e) => setLaunchAfterCreate(e.target.checked)}
                />
                <span>Immediately spawn a live Herdr execution pane after creating this agent</span>
              </label>
            )}

            <footer className="kp-modal-foot">
              <button type="button" className="cc-btn" onClick={onClose}>
                Cancel
              </button>
              <button type="submit" className="kp-gold-cta" disabled={submitting || agentName.trim().length < 2}>
                {launchAfterCreate && !editingAgentId ? <Play size={13} /> : <Check size={13} />}
                <span>
                  {submitting
                    ? 'Saving…'
                    : editingAgentId
                      ? 'Save Agent Changes'
                      : launchAfterCreate
                        ? 'Create & Launch Herdr Pane'
                        : 'Create Agent'}
                </span>
              </button>
            </footer>
          </form>
        ) : (
          <form className="kp-modal-form" onSubmit={(e) => void handleSaveVertical(e)}>
            {/* Existing Verticals Selector Bar (Edit / Delete custom) */}
            <div className="kp-studio-roster">
              <div className="kp-studio-roster-head">
                <span>Edit existing vertical or create a new domain specialist</span>
                <button type="button" className="kp-ag-text-link" onClick={resetVerticalForm}>
                  <Plus size={11} style={{ verticalAlign: 'middle' }} /> New Vertical
                </button>
              </div>
              <div className="kp-studio-chip-row">
                {verticals.map((v) => (
                  <div
                    key={v.id}
                    className={`kp-studio-item${editingVerticalId === v.id ? ' active' : ''}`}
                  >
                    <button
                      type="button"
                      className="kp-studio-item-main"
                      onClick={() => loadVerticalIntoForm(v)}
                    >
                      <span className="cc-mono" style={{ color: 'var(--cc-accent)' }}>{v.code}</span>
                      <span>{v.name}</span>
                    </button>
                    {!v.isCore && (
                      <button
                        type="button"
                        className="kp-ag-head-icon"
                        title={`Delete custom vertical ${v.code}`}
                        disabled={submitting}
                        onClick={() => ask(verticalRemoval(v), () => void handleDeleteVertical(v))}
                      >
                        <Trash2 size={11} />
                      </button>
                    )}
                  </div>
                ))}
              </div>
            </div>

            <div className="kp-form-grid-3">
              <label className="kp-field">
                <span>Code</span>
                <input
                  className="cc-input cc-mono"
                  maxLength={10}
                  disabled={Boolean(editingVerticalId)}
                  value={vertCode}
                  onChange={(e) => setVertCode(e.target.value)}
                />
              </label>

              <label className="kp-field" style={{ gridColumn: 'span 2' }}>
                <span>Vertical Name</span>
                <input
                  className="cc-input"
                  required
                  minLength={2}
                  maxLength={100}
                  placeholder="e.g. Payments & Ledger Engineering"
                  value={vertName}
                  onChange={(e) => setVertName(e.target.value)}
                />
              </label>
            </div>

            <label className="kp-field">
              <span>Domain Mission</span>
              <textarea
                className="cc-textarea"
                rows={2}
                required
                minLength={10}
                placeholder="Own Stripe webhooks, idempotent billing state machines, and ledger reconciliation tests."
                value={vertMission}
                onChange={(e) => setVertMission(e.target.value)}
              />
            </label>

            <label className="kp-field">
              <span>Central Brain Operating Instructions</span>
              <textarea
                className="cc-textarea"
                rows={2}
                value={vertInstructions}
                onChange={(e) => setVertInstructions(e.target.value)}
              />
            </label>

            {/* Per-Vertical Skill Assignment */}
            {approvedSkills.length > 0 && (
              <div className="kp-field">
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                  <Sparkles size={11} style={{ color: 'var(--cc-accent)' }} />
                  Vertical Skills ({vertSkills.length} selected)
                </span>
                <div className="kp-studio-pick-grid">
                  {approvedSkills.map((sk) => {
                    const active = vertSkills.includes(sk.slug);
                    return (
                      <button
                        key={sk.id}
                        type="button"
                        className={`kp-studio-pick-chip${active ? ' active' : ''}`}
                        onClick={() => toggleSelection(vertSkills, sk.slug, setVertSkills)}
                      >
                        <span className="kp-ag-truncate">{sk.name}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            <div className="kp-form-grid-2">
              <label className="kp-field">
                <span>Bound Centralized Herdr CLI Engine</span>
                <select
                  className="cc-select cc-mono"
                  value={vertCliId}
                  onChange={(e) => setVertCliId(e.target.value)}
                >
                  {herdrCatalog.map((cli) => (
                    <option key={cli.id} value={cli.id}>
                      {cli.name} ({cli.binary})
                    </option>
                  ))}
                </select>
              </label>

              <label className="kp-field">
                <span>Routing Keywords</span>
                <input
                  className="cc-input"
                  value={vertKeywords}
                  onChange={(e) => setVertKeywords(e.target.value)}
                />
              </label>
            </div>

            <div className="kp-form-grid-3">
              <label className="kp-field">
                <span>Authorized Tools</span>
                <input
                  className="cc-input cc-mono"
                  value={vertTools}
                  onChange={(e) => setVertTools(e.target.value)}
                />
              </label>
              <label className="kp-field">
                <span>Max Concurrent Runs</span>
                <input
                  className="cc-input cc-mono"
                  type="number"
                  min={1}
                  max={20}
                  value={vertMaxRuns}
                  onChange={(e) => setVertMaxRuns(Number(e.target.value) || 1)}
                />
              </label>
              <label className="kp-field">
                <span>Max Cost / Run (USD)</span>
                <input
                  className="cc-input cc-mono"
                  type="number"
                  min={1}
                  max={500}
                  value={vertMaxCost}
                  onChange={(e) => setVertMaxCost(Number(e.target.value) || 5)}
                />
              </label>
            </div>

            <label className="kp-check-line">
              <input
                type="checkbox"
                checked={vertCanBlock}
                onChange={(e) => setVertCanBlock(e.target.checked)}
              />
              <span>Grant high-risk veto authority in Central Brain Governance reviews</span>
            </label>

            <footer className="kp-modal-foot">
              {editingVerticalObj && !editingVerticalObj.isCore && (
                <button
                  type="button"
                  className="cc-btn"
                  style={{ marginRight: 'auto', color: 'var(--cc-danger)' }}
                  disabled={submitting}
                  onClick={() => ask(verticalRemoval(editingVerticalObj), () => void handleDeleteVertical(editingVerticalObj))}
                >
                  <Trash2 size={12} /> Delete Vertical
                </button>
              )}
              <button type="button" className="cc-btn" onClick={onClose}>
                Cancel
              </button>
              <button
                type="submit"
                className="kp-gold-cta"
                disabled={submitting || !canGovern || vertName.trim().length < 2 || vertMission.trim().length < 10}
              >
                <Terminal size={13} />
                <span>
                  {submitting
                    ? 'Saving…'
                    : editingVerticalId
                      ? 'Save Vertical Changes'
                      : 'Create Vertical & Bind Herdr CLI'}
                </span>
              </button>
            </footer>
          </form>
        )}
      </div>
      {question}
    </div>
  );
}
