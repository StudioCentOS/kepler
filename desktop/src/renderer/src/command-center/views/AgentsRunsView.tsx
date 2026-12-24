import { useMemo, useState, type FormEvent, type ReactElement } from 'react';
import { ArrowUpRight, Play, Plus, Search, Square, Trash2 } from 'lucide-react';
import type {
  Agent,
  AgentProvider,
  AgentRun,
  AgentType,
  EngineeringVertical,
  Project,
  Repository,
  Task,
} from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { agentRemoval } from '../installSummary';
import { sliceWithShowMore } from '../uiPrimitives';
import { AgentFace } from '../components/AgentFace';
import { useCommandCenterMode } from '../../affectui';
import { BorderBeam } from 'border-beam';
import { EmptyStateCard, FilterChipBar, ListShowMore, SideSheet, StepStateBadge } from '../components/UiStates';

interface AgentsRunsViewProps {
  mode: 'agents' | 'runs';
  agents: Agent[];
  runs: AgentRun[];
  projects: Project[];
  repositories: Repository[];
  tasks: Task[];
  verticals: EngineeringVertical[];
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  hideHeader?: boolean;
}

const DEFAULT_PAGE_SIZE = 15;

export function AgentsRunsView({
  mode,
  agents,
  runs,
  projects,
  repositories,
  tasks,
  verticals,
  onRefresh,
  onToast,
  hideHeader = false,
}: AgentsRunsViewProps): ReactElement {
  const { ask, question } = useAsk();
  const [selectedAgentId, setSelectedAgentId] = useState<string | null>(null);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
  const [showRegister, setShowRegister] = useState(false);
  const [showDispatch, setShowDispatch] = useState(false);

  // Filter & search state
  const [agentQuery, setAgentQuery] = useState('');
  const [agentFilter, setAgentFilter] = useState<string>('all');
  const [agentLimit, setAgentLimit] = useState(DEFAULT_PAGE_SIZE);

  const [runQuery, setRunQuery] = useState('');
  const [runFilter, setRunFilter] = useState<string>('all');
  const [runLimit, setRunLimit] = useState(DEFAULT_PAGE_SIZE);

  // Register agent form
  const [agentName, setAgentName] = useState('');
  const [agentProvider, setAgentProvider] = useState<AgentProvider>('openhands');
  const [agentType, setAgentType] = useState<AgentType>('coding');
  const [agentModel, setAgentModel] = useState('');
  const [agentCaps, setAgentCaps] = useState('code_edit, tests, pr_review');
  const [agentTools, setAgentTools] = useState('github.read, github.pr, tests.run');
  const [agentProjectId, setAgentProjectId] = useState('');
  const [agentVerticalIds, setAgentVerticalIds] = useState<string[]>(['v02-backend']);

  // Dispatch run form
  const [runProjectId, setRunProjectId] = useState(projects[0]?.id ?? '');
  const [runAgentId, setRunAgentId] = useState(agents[0]?.id ?? '');
  const [runRepoId, setRunRepoId] = useState('');
  const [runTaskId, setRunTaskId] = useState('');
  const [runBranch, setRunBranch] = useState('');
  const [runSummary, setRunSummary] = useState('');
  const [busy, setBusy] = useState(false);
  const themeMode = useCommandCenterMode();

  const filteredAgents = useMemo(() => {
    const q = agentQuery.trim().toLowerCase();
    return agents.filter((a) => {
      if (agentFilter === 'running' && a.status !== 'running') return false;
      if (agentFilter === 'connected' && a.adapterStatus !== 'connected') return false;
      if (agentFilter === 'issues' && a.status !== 'error' && a.adapterStatus !== 'not_implemented') return false;
      if (!q) return true;
      return `${a.name} ${a.provider} ${a.type} ${a.model} ${a.capabilities.join(' ')}`.toLowerCase().includes(q);
    });
  }, [agents, agentFilter, agentQuery]);

  const agentSlice = useMemo(() => sliceWithShowMore(filteredAgents, agentLimit), [filteredAgents, agentLimit]);

  const filteredRuns = useMemo(() => {
    const q = runQuery.trim().toLowerCase();
    return runs.filter((r) => {
      if (runFilter === 'active' && r.status !== 'running' && r.status !== 'queued' && r.status !== 'awaiting_approval') {
        return false;
      }
      if (runFilter === 'succeeded' && r.status !== 'succeeded') return false;
      if (runFilter === 'failed' && r.status !== 'failed' && r.status !== 'stopped') return false;
      if (!q) return true;
      const agentNameMatch = agents.find((a) => a.id === r.agentId)?.name ?? r.agentId;
      return `${r.id} ${r.summary} ${r.provider} ${r.branch ?? ''} ${agentNameMatch}`.toLowerCase().includes(q);
    });
  }, [runs, runFilter, runQuery, agents]);

  const runSlice = useMemo(() => sliceWithShowMore(filteredRuns, runLimit), [filteredRuns, runLimit]);
  const dispatchProjectId = runProjectId || projects[0]?.id || '';
  const dispatchRepos = repositories.filter((repo) => repo.projectId === dispatchProjectId);
  const dispatchTasks = tasks.filter((task) => task.projectId === dispatchProjectId);

  function toggleVertical(id: string): void {
    setAgentVerticalIds((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  }

  async function handleRegisterAgent(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      const { agent } = await api.registerAgent({
        name: agentName,
        provider: agentProvider,
        type: agentType,
        model: agentModel || 'external-runtime',
        capabilities: agentCaps.split(',').map((s) => s.trim()).filter(Boolean),
        supportedTools: agentTools.split(',').map((s) => s.trim()).filter(Boolean),
        assignedVerticalIds: agentVerticalIds,
        assignedProjectId: agentProjectId || undefined,
      });
      setAgentName('');
      setAgentModel('');
      setShowRegister(false);
      setSelectedAgentId(agent.id);
      await onRefresh();
      onToast(`Registered agent ${agent.name}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to register agent');
    } finally {
      setBusy(false);
    }
  }

  async function handleDispatchRun(e: FormEvent): Promise<void> {
    e.preventDefault();
    const targetAgent = runAgentId || agents[0]?.id;
    if (!targetAgent) {
      onToast('Register an agent first');
      return;
    }
    if (!dispatchProjectId) {
      onToast('Create a project first');
      return;
    }
    setBusy(true);
    try {
      const { run } = await api.dispatchRun({
        projectId: dispatchProjectId,
        agentId: targetAgent,
        repositoryId: runRepoId || undefined,
        taskId: runTaskId || undefined,
        branch: runBranch || undefined,
        summary: runSummary,
      });
      setRunSummary('');
      setShowDispatch(false);
      setSelectedRunId(run.id);
      await onRefresh();
      onToast(`Run ${run.id} recorded (${run.status})`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Run dispatch failed');
    } finally {
      setBusy(false);
    }
  }

  async function handleStopRun(runId: string): Promise<void> {
    try {
      await api.stopRun(runId);
      await onRefresh();
      onToast(`Stopped run ${runId}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to stop run');
    }
  }

  async function handleDeleteAgent(agent: Agent): Promise<void> {
    try {
      await api.deleteAgent(agent.id);
      if (selectedAgentId === agent.id) setSelectedAgentId(null);
      await onRefresh();
      onToast(`Removed agent ${agent.name}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to remove agent');
    }
  }

  if (mode === 'agents') {
    const activeAgent = filteredAgents.find((a) => a.id === selectedAgentId) ?? filteredAgents[0] ?? agents[0] ?? null;
    const agentRuns = activeAgent ? runs.filter((r) => r.agentId === activeAgent.id) : [];

    const runningCount = agents.filter((a) => a.status === 'running').length;
    const connectedCount = agents.filter((a) => a.adapterStatus === 'connected').length;
    const issuesCount = agents.filter((a) => a.status === 'error' || a.adapterStatus === 'not_implemented').length;

    return (
      <div className={hideHeader ? 'cc-stack-md' : 'kp-view-page'}>
        {!hideHeader ? (
          <header className="kp-view-header">
            <div>
              <h1 className="kp-view-title">Agents Registry &amp; Supervision</h1>
              <p className="kp-view-subtitle">
                Supervise external OpenHands, EROS, and MCP agents. Execution stays in external runtimes.
              </p>
            </div>
            <div className="kp-view-actions">
              <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowRegister(true)}>
                <Plus size={14} aria-hidden="true" /> Register Agent
              </button>
            </div>
          </header>
        ) : (
          <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
            <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowRegister(true)}>
              <Plus size={14} aria-hidden="true" /> Register Agent
            </button>
          </div>
        )}

        <div className="kp-view-toolbar">
          <label className="kp-search-field">
            <Search size={14} aria-hidden="true" />
            <input
              type="search"
              placeholder="Search agents by name, provider, model, or capability..."
              value={agentQuery}
              onChange={(e) => {
                setAgentQuery(e.target.value);
                setAgentLimit(DEFAULT_PAGE_SIZE);
              }}
              aria-label="Search agents"
            />
          </label>
          <FilterChipBar
            label="Filter agents"
            activeId={agentFilter}
            onChange={(id) => {
              setAgentFilter(id);
              setAgentLimit(DEFAULT_PAGE_SIZE);
            }}
            chips={[
              { id: 'all', label: 'All', count: agents.length },
              { id: 'running', label: 'Running', count: runningCount },
              { id: 'connected', label: 'Connected', count: connectedCount },
              { id: 'issues', label: 'Needs setup', count: issuesCount },
            ]}
          />
        </div>

        <SideSheet
          open={showRegister}
          title="Register Agent"
          subtitle="Connect an external OpenHands, EROS, or MCP runtime adapter."
          onClose={() => setShowRegister(false)}
        >
          <form onSubmit={handleRegisterAgent} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <label className="cc-field">
              <span className="cc-label">Agent Name</span>
              <input className="cc-input" placeholder="OpenHands Release Engineer" value={agentName} onChange={(e) => setAgentName(e.target.value)} required />
            </label>
            <label className="cc-field">
              <span className="cc-label">Execution Provider</span>
              <select className="cc-select" value={agentProvider} onChange={(e) => setAgentProvider(e.target.value as AgentProvider)}>
                <option value="openhands">OpenHands Agent Server (P0)</option>
                <option value="eros">EROS Control Plane Orchestrator (P0)</option>
                <option value="mcp">MCP Streamable HTTP (P1)</option>
                <option value="claude_code">Claude Code (NOT IMPLEMENTED)</option>
                <option value="codex">Codex (NOT IMPLEMENTED)</option>
              </select>
            </label>
            <div className="cc-grid-2">
              <label className="cc-field">
                <span className="cc-label">Agent Role / Type</span>
                <select className="cc-select" value={agentType} onChange={(e) => setAgentType(e.target.value as AgentType)}>
                  <option value="coding">Coding</option>
                  <option value="devops">DevOps / Release</option>
                  <option value="review">Code Review</option>
                  <option value="mcp">MCP Tool Runner</option>
                  <option value="orchestrator">Orchestrator</option>
                </select>
              </label>
              <label className="cc-field">
                <span className="cc-label">Model Identifier</span>
                <input className="cc-input cc-mono" placeholder="Configured on runtime server" value={agentModel} onChange={(e) => setAgentModel(e.target.value)} />
              </label>
            </div>
            <label className="cc-field">
              <span className="cc-label">Capabilities (comma separated)</span>
              <input className="cc-input" value={agentCaps} onChange={(e) => setAgentCaps(e.target.value)} />
            </label>
            <label className="cc-field">
              <span className="cc-label">Supported Tools (comma separated)</span>
              <input className="cc-input cc-mono" value={agentTools} onChange={(e) => setAgentTools(e.target.value)} />
            </label>
            <label className="cc-field">
              <span className="cc-label">Scoped Project (optional, leave empty for workspace access)</span>
              <select className="cc-select" value={agentProjectId} onChange={(e) => setAgentProjectId(e.target.value)}>
                <option value="">All authorized projects</option>
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>{p.key}: {p.name}</option>
                ))}
              </select>
            </label>
            <div className="cc-field">
              <label className="cc-label">Assigned Engineering Verticals</label>
              <div style={{ display: 'flex', flexWrap: 'wrap', gap: 12 }}>
                {verticals.map((v) => (
                  <label key={v.id} style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontSize: 'var(--cc-fs-xs)', cursor: 'pointer', minHeight: 'var(--cc-touch-min)' }}>
                    <input
                      type="checkbox"
                      checked={agentVerticalIds.includes(v.id)}
                      onChange={() => toggleVertical(v.id)}
                    />
                    <span className="cc-mono">{v.code}</span> {v.name}
                  </label>
                ))}
              </div>
            </div>
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Register Agent</button>
              <button type="button" className="cc-btn" onClick={() => setShowRegister(false)}>Cancel</button>
            </div>
          </form>
        </SideSheet>

        <div className="cc-grid-main-side">
          <div className="cc-panel">
            <div className="cc-panel-head">
              <h2 className="cc-panel-title">Registered Agents ({filteredAgents.length})</h2>
            </div>
            {filteredAgents.length === 0 ? (
              <EmptyStateCard
                title={agents.length === 0 ? 'No agents registered' : 'No matching agents'}
                description={
                  agents.length === 0
                    ? 'Register an OpenHands, EROS, or MCP agent to track status, assigned tasks, runs, and costs.'
                    : 'Clear your search or filter to see all registered agents.'
                }
                actionLabel={agents.length === 0 ? 'Register Agent' : 'Clear filters'}
                onAction={() => {
                  if (agents.length === 0) {
                    setShowRegister(true);
                  } else {
                    setAgentQuery('');
                    setAgentFilter('all');
                  }
                }}
              />
            ) : (
              <>
                <div className="kp-table-wrap">
                  <table className="cc-table">
                    <thead>
                      <tr>
                        <th>Agent</th>
                        <th>Provider</th>
                        <th>Adapter</th>
                        <th>Status</th>
                        <th>Runs</th>
                        <th>Cost</th>
                      </tr>
                    </thead>
                    <tbody>
                      {agentSlice.visible.map((a) => (
                        <tr
                          key={a.id}
                          onClick={() => setSelectedAgentId(a.id)}
                          style={{ cursor: 'pointer', background: activeAgent?.id === a.id ? 'var(--cc-accent-subtle)' : undefined }}
                        >
                          <td data-label="Agent">
                            <div className="kp-agent-cell">
                              <AgentFace
                                id={a.id}
                                name={a.name}
                                status={a.status}
                                size={30}
                                shading="crisp"
                                theme={themeMode}
                                paused={a.status !== 'running'}
                              />
                              <div style={{ minWidth: 0 }}>
                                <div style={{ fontWeight: 500 }}>{a.name}</div>
                                <div className="cc-row-meta">{a.type} · {a.model}</div>
                              </div>
                            </div>
                          </td>
                          <td data-label="Provider" className="cc-mono">{a.provider}</td>
                          <td data-label="Adapter">
                            <StepStateBadge status={a.adapterStatus} />
                          </td>
                          <td data-label="Status">
                            <StepStateBadge status={a.status} />
                          </td>
                          <td data-label="Runs" className="cc-num">{a.totalRuns}</td>
                          <td data-label="Cost" className="cc-mono">${a.totalCostUsd.toFixed(2)}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
                {agentSlice.hasMore && (
                  <ListShowMore
                    remaining={agentSlice.remaining}
                    total={agentSlice.total}
                    onShowMore={() => setAgentLimit((n) => n + DEFAULT_PAGE_SIZE)}
                  />
                )}
              </>
            )}
          </div>

          <div className="cc-panel">
            <div className="cc-panel-head">
              <div className="kp-agent-cell">
                {activeAgent ? (
                  <AgentFace id={activeAgent.id} name={activeAgent.name} status={activeAgent.status} size={34} theme={themeMode} />
                ) : null}
                <h2 className="cc-panel-title">{activeAgent ? activeAgent.name : 'Agent Detail'}</h2>
              </div>
              {activeAgent && (
                <button
                  type="button"
                  className="cc-btn cc-btn-sm cc-btn-danger"
                  onClick={() => ask(agentRemoval(activeAgent.name), () => void handleDeleteAgent(activeAgent))}
                  title="Remove agent"
                >
                  <Trash2 size={12} aria-hidden="true" /> Remove
                </button>
              )}
            </div>
            {activeAgent ? (
              <div className="cc-panel-body">
                <div className="cc-row-meta" style={{ marginBottom: 12 }}>
                  Provider: <span className="cc-mono">{activeAgent.provider}</span> · Adapter: {activeAgent.adapterStatus} · Model: {activeAgent.model}
                </div>
                {activeAgent.adapterStatus === 'not_implemented' && (
                  <div className="cc-alert warn">
                    Adapter <strong>{activeAgent.provider}</strong> is declared as NOT IMPLEMENTED. Configure OpenHands or EROS to dispatch live runs.
                  </div>
                )}
                {activeAgent.lastError && <div className="cc-alert error">{activeAgent.lastError}</div>}
                <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Assigned Verticals</div>
                <div className="cc-row-meta" style={{ marginBottom: 12 }}>
                  {activeAgent.assignedVerticalIds.length > 0
                    ? activeAgent.assignedVerticalIds
                        .map((vid) => {
                          const v = verticals.find((item) => item.id === vid);
                          return v ? `${v.code} ${v.name}` : vid;
                        })
                        .join(' · ')
                    : 'None assigned (general pool)'}
                </div>
                <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Capabilities &amp; Supported Tools</div>
                <div className="cc-row-meta" style={{ marginBottom: 12 }}>
                  {activeAgent.capabilities.join(' · ') || 'None specified'}
                  {activeAgent.supportedTools.length > 0 ? ` · Tools: ${activeAgent.supportedTools.join(', ')}` : ''}
                </div>
                <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Availability &amp; Usage</div>
                <div className="cc-row-meta cc-mono" style={{ marginBottom: 16 }}>
                  Availability: {activeAgent.availability} · Tokens: {activeAgent.usage?.totalTokens ?? 0} · Cost: ${activeAgent.totalCostUsd.toFixed(2)}
                </div>
                <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8 }}>Recent Runs ({agentRuns.length})</div>
                {agentRuns.length === 0 ? (
                  <div className="cc-row-meta">No runs dispatched for this agent yet.</div>
                ) : (
                  agentRuns.slice(0, 6).map((r) => (
                    <div key={r.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--cc-border)', display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
                      <span><span className="cc-mono" style={{ color: 'var(--cc-text-3)', marginRight: 8 }}>{r.id}</span>{r.summary}</span>
                      <StepStateBadge status={r.unproven ? 'unproven' : r.status} />
                    </div>
                  ))
                )}
              </div>
            ) : (
              <EmptyStateCard
                title="No agent selected"
                description="Select an agent from the registry to inspect adapter state, capabilities, and execution history."
              />
            )}
          </div>
        </div>
        {question}
      </div>
    );
  }

  // Runs & Execution View
  const activeRun = filteredRuns.find((r) => r.id === selectedRunId) ?? filteredRuns[0] ?? runs[0] ?? null;
  const resolveAgentName = (id: string) => agents.find((a) => a.id === id)?.name ?? id;
  const repoName = (id?: string) => (id ? repositories.find((r) => r.id === id)?.fullName ?? id : 'Unassigned');
  const projectName = (id?: string) => (id ? projects.find((p) => p.id === id)?.key ?? id : 'Workspace');

  const activeRunsCount = runs.filter((r) => r.status === 'running' || r.status === 'queued' || r.status === 'awaiting_approval').length;
  const succeededRunsCount = runs.filter((r) => r.status === 'succeeded').length;
  const failedRunsCount = runs.filter((r) => r.status === 'failed' || r.status === 'stopped').length;

  return (
    <div className={hideHeader ? 'cc-stack-md' : 'kp-view-page'}>
      {!hideHeader ? (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Runs &amp; Execution Supervision</h1>
            <p className="kp-view-subtitle">
              Inspect run status, event streams, logs, evidence, PR links, and authorized Stop or Dispatch actions.
            </p>
          </div>
          <div className="kp-view-actions">
            <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowDispatch(true)}>
              <Play size={13} aria-hidden="true" /> Dispatch Run
            </button>
          </div>
        </header>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
          <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowDispatch(true)}>
            <Play size={13} aria-hidden="true" /> Dispatch Run
          </button>
        </div>
      )}

      <div className="kp-view-toolbar">
        <label className="kp-search-field">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            placeholder="Search runs by ID, objective, agent, or branch..."
            value={runQuery}
            onChange={(e) => {
              setRunQuery(e.target.value);
              setRunLimit(DEFAULT_PAGE_SIZE);
            }}
            aria-label="Search runs"
          />
        </label>
        <FilterChipBar
          label="Filter runs"
          activeId={runFilter}
          onChange={(id) => {
            setRunFilter(id);
            setRunLimit(DEFAULT_PAGE_SIZE);
          }}
          chips={[
            { id: 'all', label: 'All', count: runs.length },
            { id: 'active', label: 'Active', count: activeRunsCount },
            { id: 'succeeded', label: 'Completed', count: succeededRunsCount },
            { id: 'failed', label: 'Failed or stopped', count: failedRunsCount },
          ]}
        />
      </div>

      <SideSheet
        open={showDispatch}
        title="Dispatch Run"
        subtitle="Send an execution objective to a registered external runtime."
        onClose={() => setShowDispatch(false)}
      >
        <form onSubmit={handleDispatchRun} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <label className="cc-field">
            <span className="cc-label">Project</span>
            <select
              className="cc-select"
              value={dispatchProjectId}
              onChange={(e) => {
                setRunProjectId(e.target.value);
                setRunRepoId('');
                setRunTaskId('');
              }}
              required
            >
              {projects.length === 0 && <option value="">Create a project first</option>}
              {projects.map((p) => (
                <option key={p.id} value={p.id}>{p.key}: {p.name}</option>
              ))}
            </select>
          </label>
          <label className="cc-field">
            <span className="cc-label">Target Agent</span>
            <select className="cc-select" value={runAgentId || agents[0]?.id || ''} onChange={(e) => setRunAgentId(e.target.value)} required>
              {agents.length === 0 && <option value="">Register an agent first</option>}
              {agents.map((a) => (
                <option key={a.id} value={a.id}>{a.name} ({a.provider}, {a.adapterStatus})</option>
              ))}
            </select>
          </label>
          <label className="cc-field">
            <span className="cc-label">Repository (optional)</span>
            <select className="cc-select" value={runRepoId} onChange={(e) => setRunRepoId(e.target.value)}>
              <option value="">None</option>
              {dispatchRepos.map((r) => (
                <option key={r.id} value={r.id}>{r.fullName}</option>
              ))}
            </select>
          </label>
          <div className="cc-grid-2">
            <label className="cc-field">
              <span className="cc-label">Linked Task (optional)</span>
              <select className="cc-select" value={runTaskId} onChange={(e) => setRunTaskId(e.target.value)}>
                <option value="">None</option>
                {dispatchTasks.map((t) => (
                  <option key={t.id} value={t.id}>{t.key}: {t.title}</option>
                ))}
              </select>
            </label>
            <label className="cc-field">
              <span className="cc-label">Branch (optional)</span>
              <input className="cc-input cc-mono" placeholder="main" value={runBranch} onChange={(e) => setRunBranch(e.target.value)} />
            </label>
          </div>
          <label className="cc-field">
            <span className="cc-label">Run Objective / Instructions</span>
            <textarea className="cc-textarea" placeholder="Run integration tests and generate remediation patch proposal" value={runSummary} onChange={(e) => setRunSummary(e.target.value)} required />
          </label>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || agents.length === 0 || projects.length === 0}>Dispatch to Runtime</button>
            <button type="button" className="cc-btn" onClick={() => setShowDispatch(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      <div className="cc-grid-main-side">
        <div className="cc-panel">
          <div className="cc-panel-head">
            <h2 className="cc-panel-title">Execution History ({filteredRuns.length})</h2>
          </div>
          {filteredRuns.length === 0 ? (
            <EmptyStateCard
              title={runs.length === 0 ? 'No runs recorded' : 'No matching runs'}
              description={
                runs.length === 0
                  ? 'Dispatch a run through a configured OpenHands or EROS agent to inspect live progress and evidence.'
                  : 'Clear your search or status filter to view all recorded runs.'
              }
              actionLabel={runs.length === 0 ? 'Dispatch Run' : 'Clear filters'}
              onAction={() => {
                if (runs.length === 0) {
                  setShowDispatch(true);
                } else {
                  setRunQuery('');
                  setRunFilter('all');
                }
              }}
            />
          ) : (
            <>
              <div className="kp-table-wrap">
                <div className="kp-run-list" role="table" aria-label="Execution history">
                  <div role="rowgroup">
                    <div className="kp-run-head" role="row">
                      <span role="columnheader">Run ID</span>
                      <span role="columnheader">Objective</span>
                      <span role="columnheader">Agent</span>
                      <span role="columnheader">Status</span>
                      <span role="columnheader">Action</span>
                    </div>
                  </div>
                  <div role="rowgroup">
                    {runSlice.visible.map((r) => {
                      const selected = activeRun?.id === r.id;
                      const lit = r.status === 'running' || r.status === 'awaiting_approval';
                      const row = (
                        <div
                          className="kp-run-row"
                          role="row"
                          tabIndex={0}
                          aria-selected={selected}
                          data-selected={selected ? '' : undefined}
                          onClick={() => setSelectedRunId(r.id)}
                          onKeyDown={(event) => {
                            if (event.key === 'Enter' || event.key === ' ') {
                              event.preventDefault();
                              setSelectedRunId(r.id);
                            }
                          }}
                        >
                          <span className="cc-mono kp-run-id" role="cell">{r.id}</span>
                          <span className="kp-run-objective" role="cell">
                            <span className="kp-run-summary">{r.summary}</span>
                            <span className="cc-row-meta">{projectName(r.projectId)} · {repoName(r.repositoryId)}{r.branch ? ` @ ${r.branch}` : ''}</span>
                          </span>
                          <span className="kp-run-agent" role="cell">{resolveAgentName(r.agentId)}</span>
                          <span role="cell">
                            <StepStateBadge status={r.unproven ? 'unproven' : r.status} />
                          </span>
                          <span role="cell" onClick={(e) => e.stopPropagation()}>
                            {(r.status === 'running' || r.status === 'queued' || r.status === 'awaiting_approval') && (
                              <button type="button" className="cc-btn cc-btn-sm cc-btn-danger" onClick={() => void handleStopRun(r.id)}>
                                <Square size={11} aria-hidden="true" /> Stop
                              </button>
                            )}
                          </span>
                        </div>
                      );
                      return lit ? (
                        <BorderBeam
                          key={r.id}
                          className="kp-run-beam"
                          role="presentation"
                          size="md"
                          colorVariant="ocean"
                          theme={themeMode}
                          borderRadius={8}
                          strength={1.8}
                        >
                          {row}
                        </BorderBeam>
                      ) : (
                        <div key={r.id} role="presentation">{row}</div>
                      );
                    })}
                  </div>
                </div>
              </div>
              {runSlice.hasMore && (
                <ListShowMore
                  remaining={runSlice.remaining}
                  total={runSlice.total}
                  onShowMore={() => setRunLimit((n) => n + DEFAULT_PAGE_SIZE)}
                />
              )}
            </>
          )}
        </div>

        <div className="cc-panel">
          <div className="cc-panel-head">
            <h2 className="cc-panel-title cc-mono">{activeRun ? activeRun.id : 'Run Inspector'}</h2>
            {activeRun?.workspaceUrl && (
              <a href={activeRun.workspaceUrl} target="_blank" rel="noopener noreferrer" className="cc-btn cc-btn-sm">
                Workspace <ArrowUpRight size={12} aria-hidden="true" />
              </a>
            )}
          </div>
          {activeRun ? (
            <div className="cc-panel-body">
              <div style={{ fontWeight: 600, marginBottom: 4 }}>{activeRun.summary}</div>
              <div className="cc-row-meta" style={{ marginBottom: 12 }}>
                Provider: <span className="cc-mono">{activeRun.provider}</span> · Triggered by {activeRun.triggeredBy} · Cost ${activeRun.costUsd.toFixed(2)}
                {activeRun.durationMs !== undefined ? ` · ${(activeRun.durationMs / 1000).toFixed(1)}s` : ''}
              </div>
              <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8 }}>Event Stream</div>
              {activeRun.events.map((ev) => (
                <div key={ev.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--cc-border)' }}>
                  <div style={{ fontSize: 'var(--cc-fs-xs)', color: ev.level === 'error' ? 'var(--cc-danger)' : ev.level === 'warn' ? 'var(--cc-warn)' : 'var(--cc-text)' }}>
                    {ev.step ? `[${ev.step}] ` : ''}{ev.message}
                  </div>
                  <div className="cc-row-meta cc-mono">{new Date(ev.timestamp).toLocaleString()}</div>
                </div>
              ))}
              {activeRun.logs.length > 0 && (
                <>
                  <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginTop: 16, marginBottom: 8 }}>Logs</div>
                  <pre className="cc-mono" style={{ background: 'var(--cc-bg)', border: '1px solid var(--cc-border)', borderRadius: 'var(--cc-radius-sm)', padding: 12, fontSize: 'var(--cc-fs-xs)', overflowX: 'auto', margin: 0 }}>
                    {activeRun.logs.join('\n')}
                  </pre>
                </>
              )}
            </div>
          ) : (
            <EmptyStateCard
              title="No run selected"
              description="Select a run from the history table to inspect its event timeline, logs, and runtime links."
            />
          )}
        </div>
      </div>
    </div>
  );
}
