import { useEffect, useMemo, useState, type FormEvent, type ReactElement } from 'react';
import { Plus, Save, Search, ShieldAlert, Trash2 } from 'lucide-react';
import type {
  Agent,
  EngineeringVertical,
  MemoryEntry,
  ModelRoute,
  OrchestrationPlan,
  Repository,
  Task,
} from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { verticalRemoval } from '../installSummary';
import { sliceWithShowMore } from '../uiPrimitives';
import { EmptyStateCard, FilterChipBar, ListShowMore, SideSheet, StepStateBadge } from '../components/UiStates';

interface VerticalsViewProps {
  verticals: EngineeringVertical[];
  agents: Agent[];
  tasks: Task[];
  plans: OrchestrationPlan[];
  memoryEntries: MemoryEntry[];
  repositories: Repository[];
  modelRoutes: ModelRoute[];
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  hideHeader?: boolean;
}

const DEFAULT_PAGE_SIZE = 16;

export function VerticalsView({
  verticals,
  agents,
  tasks,
  plans,
  memoryEntries,
  repositories,
  modelRoutes,
  onRefresh,
  onToast,
  hideHeader = false,
}: VerticalsViewProps): ReactElement {
  const { ask, question } = useAsk();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [search, setSearch] = useState('');
  const [statusFilter, setStatusFilter] = useState<string>('all');
  const [limit, setLimit] = useState(DEFAULT_PAGE_SIZE);
  const [detailTab, setDetailTab] = useState<'overview' | 'rules' | 'activity' | 'memory' | 'config'>('overview');
  const [showCreate, setShowCreate] = useState(false);

  // Create custom vertical state
  const [newCode, setNewCode] = useState('');
  const [newName, setNewName] = useState('');
  const [newMission, setNewMission] = useState('');
  const [newTools, setNewTools] = useState('github.read, tests.run');
  const [newKeywords, setNewKeywords] = useState('');
  const [newCanBlock, setNewCanBlock] = useState(false);

  // Edit active vertical state
  const [editDraftId, setEditDraftId] = useState<string | null>(null);
  const [editMission, setEditMission] = useState('');
  const [editInstructions, setEditInstructions] = useState('');
  const [editTools, setEditTools] = useState('');
  const [editKeywords, setEditKeywords] = useState('');
  const [editCriteria, setEditCriteria] = useState('');
  const [editEscalation, setEditEscalation] = useState('');
  const [editMaxRuns, setEditMaxRuns] = useState('3');
  const [editMaxCost, setEditMaxCost] = useState('5');
  const [editStatus, setEditStatus] = useState<'active' | 'paused'>('active');
  const [busy, setBusy] = useState(false);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return verticals.filter((v) => {
      if (statusFilter === 'active' && v.status !== 'active') return false;
      if (statusFilter === 'paused' && v.status !== 'paused') return false;
      if (statusFilter === 'gate' && !v.canBlockHighRisk) return false;
      if (!q) return true;
      return `${v.code} ${v.name} ${v.mission} ${v.routingKeywords.join(' ')}`.toLowerCase().includes(q);
    });
  }, [verticals, statusFilter, search]);

  const verticalSlice = useMemo(() => sliceWithShowMore(filtered, limit), [filtered, limit]);
  const active = filtered.find((v) => v.id === selectedId) ?? filtered[0] ?? verticals[0] ?? null;

  const activeCount = verticals.filter((v) => v.status === 'active').length;
  const pausedCount = verticals.filter((v) => v.status === 'paused').length;
  const gateCount = verticals.filter((v) => v.canBlockHighRisk).length;

  function loadEditDraft(v: EngineeringVertical): void {
    setEditDraftId(v.id);
    setEditMission(v.mission);
    setEditInstructions(v.operatingInstructions);
    setEditTools(v.authorizedTools.join(', '));
    setEditKeywords(v.routingKeywords.join(', '));
    setEditCriteria(v.completionCriteria.join('\n'));
    setEditEscalation(v.escalationRules.join('\n'));
    setEditMaxRuns(String(v.operationalLimits.maxConcurrentRuns));
    setEditMaxCost(String(v.operationalLimits.maxCostPerRunUsd));
    setEditStatus(v.status);
  }

  useEffect(() => {
    if (detailTab === 'config' && active && editDraftId !== active.id) {
      loadEditDraft(active);
    }
  }, [detailTab, active, editDraftId]);

  async function handleCreateVertical(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      const { vertical } = await api.createVertical({
        code: newCode || undefined,
        name: newName,
        mission: newMission,
        canBlockHighRisk: newCanBlock,
        authorizedTools: newTools.split(',').map((s) => s.trim()).filter(Boolean),
        routingKeywords: newKeywords.split(',').map((s) => s.trim()).filter(Boolean),
      });
      setNewCode('');
      setNewName('');
      setNewMission('');
      setNewKeywords('');
      setNewCanBlock(false);
      setShowCreate(false);
      setSelectedId(vertical.id);
      await onRefresh();
      onToast(`Registered engineering vertical ${vertical.code} ${vertical.name}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create vertical');
    } finally {
      setBusy(false);
    }
  }

  async function handleSaveConfig(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!active) return;
    setBusy(true);
    try {
      await api.updateVertical(active.id, {
        mission: editMission,
        operatingInstructions: editInstructions,
        status: editStatus,
        authorizedTools: editTools.split(',').map((s) => s.trim()).filter(Boolean),
        routingKeywords: editKeywords.split(',').map((s) => s.trim()).filter(Boolean),
        completionCriteria: editCriteria.split('\n').map((s) => s.trim()).filter(Boolean),
        escalationRules: editEscalation.split('\n').map((s) => s.trim()).filter(Boolean),
        operationalLimits: {
          maxConcurrentRuns: Number(editMaxRuns) || 3,
          maxCostPerRunUsd: Number(editMaxCost) || 5,
          requireReviewOnDiff: active.operationalLimits.requireReviewOnDiff,
          allowProductionMutation: active.operationalLimits.allowProductionMutation,
        },
      });
      await onRefresh();
      onToast(`Saved configuration for ${active.code} ${active.name}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update vertical');
    } finally {
      setBusy(false);
    }
  }

  async function handleDeleteVertical(v: EngineeringVertical): Promise<void> {
    try {
      await api.deleteVertical(v.id);
      setSelectedId(null);
      await onRefresh();
      onToast(`Deleted custom vertical ${v.code}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete vertical');
    }
  }

  const linkedAgents = active ? agents.filter((a) => a.assignedVerticalIds.includes(active.id)) : [];
  const linkedTasks = active ? tasks.filter((t) => t.verticalId === active.id) : [];
  const linkedPlans = active ? plans.filter((p) => p.involvedVerticalIds.includes(active.id)) : [];
  const linkedMemory = active ? memoryEntries.filter((m) => m.verticalId === active.id && m.status !== 'invalidated') : [];
  const linkedRoutes = active
    ? modelRoutes.filter((r) => r.verticalIds.length === 0 || r.verticalIds.includes(active.id))
    : [];

  return (
    <div className={hideHeader ? 'cc-stack-md' : 'kp-view-page'}>
      {!hideHeader ? (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Engineering Verticals Registry ({verticals.length})</h1>
            <p className="kp-view-subtitle">
              Specialist engineering verticals (V01 to V12 plus custom) with missions, tools, limits, escalation rules, and memory.
            </p>
          </div>
          <div className="kp-view-actions">
            <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowCreate(true)}>
              <Plus size={14} aria-hidden="true" /> Register Custom Vertical
            </button>
          </div>
        </header>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
          <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowCreate(true)}>
            <Plus size={14} aria-hidden="true" /> Register Custom Vertical
          </button>
        </div>
      )}

      <div className="kp-view-toolbar">
        <label className="kp-search-field">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            placeholder="Filter verticals by code, name, or routing keyword..."
            value={search}
            onChange={(e) => {
              setSearch(e.target.value);
              setLimit(DEFAULT_PAGE_SIZE);
            }}
            aria-label="Filter verticals"
          />
        </label>
        <FilterChipBar
          label="Filter verticals"
          activeId={statusFilter}
          onChange={(id) => {
            setStatusFilter(id);
            setLimit(DEFAULT_PAGE_SIZE);
          }}
          chips={[
            { id: 'all', label: 'All', count: verticals.length },
            { id: 'active', label: 'Active', count: activeCount },
            { id: 'paused', label: 'Paused', count: pausedCount },
            { id: 'gate', label: 'Security Gate', count: gateCount },
          ]}
        />
      </div>

      <SideSheet
        open={showCreate}
        title="Register Custom Vertical"
        subtitle="Add a specialist engineering discipline for Central Brain routing."
        onClose={() => setShowCreate(false)}
      >
        <form onSubmit={handleCreateVertical} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="cc-grid-2">
            <label className="cc-field">
              <span className="cc-label">Vertical Name</span>
              <input className="cc-input" placeholder="Platform Observability & FinOps" value={newName} onChange={(e) => setNewName(e.target.value)} required />
            </label>
            <label className="cc-field">
              <span className="cc-label">Code (optional, e.g. V13)</span>
              <input className="cc-input cc-mono" placeholder="V13" value={newCode} onChange={(e) => setNewCode(e.target.value)} />
            </label>
          </div>
          <label className="cc-field">
            <span className="cc-label">Mission</span>
            <textarea className="cc-textarea" style={{ minHeight: 72 }} placeholder="Define operational scope, ownership, and quality guarantees..." value={newMission} onChange={(e) => setNewMission(e.target.value)} required />
          </label>
          <label className="cc-field">
            <span className="cc-label">Authorized Tools (comma separated)</span>
            <input className="cc-input cc-mono" value={newTools} onChange={(e) => setNewTools(e.target.value)} />
          </label>
          <label className="cc-field">
            <span className="cc-label">Routing Keywords (comma separated)</span>
            <input className="cc-input" placeholder="finops, billing, cost, metrics" value={newKeywords} onChange={(e) => setNewKeywords(e.target.value)} />
          </label>
          <label style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontSize: 'var(--cc-fs-xs)', minHeight: 'var(--cc-touch-min)', cursor: 'pointer' }}>
            <input type="checkbox" checked={newCanBlock} onChange={(e) => setNewCanBlock(e.target.checked)} />
            Grant blocking authority on high-risk operations (Security Gate)
          </label>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Register Vertical</button>
            <button type="button" className="cc-btn" onClick={() => setShowCreate(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      <div className="cc-grid-main-side">
        <div className="cc-panel">
          <div className="cc-panel-head">
            <h2 className="cc-panel-title">Verticals ({filtered.length})</h2>
          </div>
          {filtered.length === 0 ? (
            <EmptyStateCard
              title="No verticals match"
              description="Clear the search query or filter chip to display all configured verticals."
              actionLabel="Reset filters"
              onAction={() => {
                setSearch('');
                setStatusFilter('all');
              }}
            />
          ) : (
            <>
              <div className="cc-row-list">
                {verticalSlice.visible.map((v) => (
                  <button
                    key={v.id}
                    type="button"
                    className="cc-row-item"
                    onClick={() => {
                      setSelectedId(v.id);
                      if (detailTab === 'config') loadEditDraft(v);
                    }}
                    style={{
                      width: '100%',
                      border: 'none',
                      textAlign: 'left',
                      cursor: 'pointer',
                      background: active?.id === v.id ? 'var(--cc-accent-subtle)' : 'transparent',
                    }}
                  >
                    <div style={{ minWidth: 0 }}>
                      <div className="cc-row-title">
                        <span className="cc-mono" style={{ color: 'var(--cc-accent)', marginRight: 8 }}>{v.code}</span>
                        {v.name}
                      </div>
                      <div className="cc-row-meta">
                        {v.capabilities.length} capabilities · {v.authorizedTools.length} tools ·{' '}
                        {agents.filter((a) => a.assignedVerticalIds.includes(v.id)).length} agents
                        {v.canBlockHighRisk ? ' · High-Risk Gate Authority' : ''}
                      </div>
                    </div>
                    <StepStateBadge status={v.status === 'active' ? 'ready' : 'waiting'} detail={v.status} />
                  </button>
                ))}
              </div>
              {verticalSlice.hasMore && (
                <ListShowMore
                  remaining={verticalSlice.remaining}
                  total={verticalSlice.total}
                  onShowMore={() => setLimit((n) => n + DEFAULT_PAGE_SIZE)}
                />
              )}
            </>
          )}
        </div>

        <div className="cc-panel">
          {active ? (
            <>
              <div className="cc-panel-head" style={{ flexWrap: 'wrap' }}>
                <div>
                  <h2 className="cc-panel-title">
                    <span className="cc-mono" style={{ color: 'var(--cc-accent)', marginRight: 8 }}>{active.code}</span>
                    {active.name}
                  </h2>
                  <span className="cc-panel-sub">
                    {active.isCore ? 'Core Vertical' : 'Custom Vertical'} · Max concurrent runs: {active.operationalLimits.maxConcurrentRuns} · Cap: ${active.operationalLimits.maxCostPerRunUsd}/run
                  </span>
                </div>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <div className="cc-tabs">
                    <button type="button" className={`cc-tab ${detailTab === 'overview' ? 'active' : ''}`} onClick={() => setDetailTab('overview')}>Overview</button>
                    <button type="button" className={`cc-tab ${detailTab === 'rules' ? 'active' : ''}`} onClick={() => setDetailTab('rules')}>Rules &amp; Tools</button>
                    <button type="button" className={`cc-tab ${detailTab === 'activity' ? 'active' : ''}`} onClick={() => setDetailTab('activity')}>Agents &amp; Plans</button>
                    <button type="button" className={`cc-tab ${detailTab === 'memory' ? 'active' : ''}`} onClick={() => setDetailTab('memory')}>Memory ({linkedMemory.length})</button>
                    <button
                      type="button"
                      className={`cc-tab ${detailTab === 'config' ? 'active' : ''}`}
                      onClick={() => {
                        setDetailTab('config');
                        loadEditDraft(active);
                      }}
                    >
                      Configure
                    </button>
                  </div>
                  {!active.isCore && (
                    <button type="button" className="cc-btn cc-btn-sm cc-btn-danger" onClick={() => ask(verticalRemoval(active), () => void handleDeleteVertical(active))} aria-label={`Delete ${active.code}`}>
                      <Trash2 size={12} aria-hidden="true" />
                    </button>
                  )}
                </div>
              </div>

              <div className="cc-panel-body">
                {detailTab === 'overview' && (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
                    {active.canBlockHighRisk && (
                      <div className="cc-alert warn" style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 0 }}>
                        <ShieldAlert size={15} aria-hidden="true" />
                        <span>
                          <strong>Blocking Policy Authority:</strong> This vertical automatically intercepts high-risk operations and enforces System 3 Supervised Execution with mandatory human approval.
                        </span>
                      </div>
                    )}
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Mission</div>
                      <p style={{ margin: 0, color: 'var(--cc-text-2)' }}>{active.mission}</p>
                    </div>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8 }}>Capabilities ({active.capabilities.length})</div>
                      {active.capabilities.map((cap) => (
                        <div key={cap.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--cc-border)' }}>
                          <div style={{ fontWeight: 500 }}>{cap.name}</div>
                          <div className="cc-row-meta">{cap.description}</div>
                        </div>
                      ))}
                    </div>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Brain Routing Keywords</div>
                      <div className="cc-row-meta cc-mono">{active.routingKeywords.join(' · ') || 'None configured'}</div>
                    </div>
                    <div className="cc-grid-2">
                      <div>
                        <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Assigned Agents</div>
                        <div className="cc-kpi-value" style={{ fontSize: 'var(--cc-fs-lg)' }}>{linkedAgents.length}</div>
                      </div>
                      <div>
                        <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Brain Plans &amp; Tasks</div>
                        <div className="cc-kpi-value" style={{ fontSize: 'var(--cc-fs-lg)' }}>{linkedPlans.length} / {linkedTasks.length}</div>
                      </div>
                    </div>
                  </div>
                )}

                {detailTab === 'rules' && (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Operating Instructions</div>
                      <p style={{ margin: 0, color: 'var(--cc-text-2)' }}>{active.operatingInstructions}</p>
                    </div>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Authorized Tools</div>
                      <div className="cc-row-meta cc-mono">{active.authorizedTools.join(' · ') || 'None'}</div>
                    </div>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Completion Criteria</div>
                      {active.completionCriteria.map((c, i) => (
                        <div key={i} className="cc-row-meta" style={{ padding: '2px 0', color: 'var(--cc-text-2)' }}>• {c}</div>
                      ))}
                    </div>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Escalation Rules</div>
                      {active.escalationRules.map((r, i) => (
                        <div key={i} className="cc-row-meta" style={{ padding: '2px 0', color: 'var(--cc-warn)' }}>• {r}</div>
                      ))}
                    </div>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 4 }}>Accessible Repositories ({active.accessibleRepositoryIds.length || repositories.length})</div>
                      <div className="cc-row-meta">
                        {active.accessibleRepositoryIds.length === 0
                          ? 'All authorized project repositories (inherits user and project RBAC scope).'
                          : active.accessibleRepositoryIds.join(', ')}
                      </div>
                    </div>
                  </div>
                )}

                {detailTab === 'activity' && (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8 }}>Linked Agents ({linkedAgents.length})</div>
                      {linkedAgents.length === 0 ? (
                        <div className="cc-row-meta">No agents specifically pinned to {active.code}. Assign agents in Agents Registry.</div>
                      ) : (
                        linkedAgents.map((a) => (
                          <div key={a.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--cc-border)', display: 'flex', justifyContent: 'space-between' }}>
                            <span><strong>{a.name}</strong> · <span className="cc-mono">{a.provider}</span> ({a.model})</span>
                            <span className="cc-row-meta">{a.availability} · {a.totalRuns} runs</span>
                          </div>
                        ))
                      )}
                    </div>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8 }}>Eligible Configured Model Routes ({linkedRoutes.length})</div>
                      {linkedRoutes.length === 0 ? (
                        <div className="cc-row-meta">No configured routes in Governance Model Router yet.</div>
                      ) : (
                        linkedRoutes.map((r) => (
                          <div key={r.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--cc-border)', display: 'flex', justifyContent: 'space-between' }}>
                            <span>{r.name} (<span className="cc-mono">{r.provider}/{r.modelId}</span>)</span>
                            <span className="cc-row-meta">{r.configured ? 'configured' : 'unconfigured'} · {r.totalRequests} reqs</span>
                          </div>
                        ))
                      )}
                    </div>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8 }}>Orchestration Plans Involving {active.code} ({linkedPlans.length})</div>
                      {linkedPlans.length === 0 ? (
                        <div className="cc-row-meta">No Brain plans have engaged this vertical yet.</div>
                      ) : (
                        linkedPlans.slice(0, 8).map((p) => (
                          <div key={p.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--cc-border)', display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
                            <span><span className="cc-mono" style={{ color: 'var(--cc-text-3)', marginRight: 8 }}>{p.id}</span>{p.title}</span>
                            <StepStateBadge status={p.stage} detail={p.riskLevel} />
                          </div>
                        ))
                      )}
                    </div>
                  </div>
                )}

                {detailTab === 'memory' && (
                  <div>
                    <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8 }}>Vertical Technical Memory ({linkedMemory.length})</div>
                    {linkedMemory.length === 0 ? (
                      <EmptyStateCard
                        title={`No memory for ${active.code}`}
                        description="Create technical memory entries in Knowledge to teach this vertical durable rules."
                      />
                    ) : (
                      linkedMemory.map((m) => (
                        <div key={m.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--cc-border)' }}>
                          <div style={{ fontWeight: 500 }}>{m.title} <span className="cc-row-meta cc-mono">v{m.version} · {m.type}</span></div>
                          <div className="cc-row-meta" style={{ color: 'var(--cc-text-2)', marginTop: 4 }}>{m.content}</div>
                          <div className="cc-row-meta">Source: {m.source} · Author: {m.author}</div>
                        </div>
                      ))
                    )}
                  </div>
                )}

                {detailTab === 'config' && (
                  <form onSubmit={handleSaveConfig}>
                    <div className="cc-grid-2">
                      <label className="cc-field">
                        <span className="cc-label">Operational Status</span>
                        <select className="cc-select" value={editStatus} onChange={(e) => setEditStatus(e.target.value as 'active' | 'paused')}>
                          <option value="active">Active (eligible for Brain routing)</option>
                          <option value="paused">Paused</option>
                        </select>
                      </label>
                      <div className="cc-grid-2">
                        <label className="cc-field">
                          <span className="cc-label">Max Concurrent Runs</span>
                          <input type="number" min="1" max="20" className="cc-input cc-mono" value={editMaxRuns} onChange={(e) => setEditMaxRuns(e.target.value)} />
                        </label>
                        <label className="cc-field">
                          <span className="cc-label">Max Cost / Run (USD)</span>
                          <input type="number" min="1" max="500" className="cc-input cc-mono" value={editMaxCost} onChange={(e) => setEditMaxCost(e.target.value)} />
                        </label>
                      </div>
                    </div>
                    <label className="cc-field">
                      <span className="cc-label">Mission</span>
                      <textarea className="cc-textarea" style={{ minHeight: 60 }} value={editMission} onChange={(e) => setEditMission(e.target.value)} required />
                    </label>
                    <label className="cc-field">
                      <span className="cc-label">Operating Instructions</span>
                      <textarea className="cc-textarea" style={{ minHeight: 72 }} value={editInstructions} onChange={(e) => setEditInstructions(e.target.value)} />
                    </label>
                    <div className="cc-grid-2">
                      <label className="cc-field">
                        <span className="cc-label">Authorized Tools (comma separated)</span>
                        <input className="cc-input cc-mono" value={editTools} onChange={(e) => setEditTools(e.target.value)} />
                      </label>
                      <label className="cc-field">
                        <span className="cc-label">Routing Keywords (comma separated)</span>
                        <input className="cc-input" value={editKeywords} onChange={(e) => setEditKeywords(e.target.value)} />
                      </label>
                    </div>
                    <div className="cc-grid-2">
                      <label className="cc-field">
                        <span className="cc-label">Completion Criteria (one per line)</span>
                        <textarea className="cc-textarea" style={{ minHeight: 72 }} value={editCriteria} onChange={(e) => setEditCriteria(e.target.value)} />
                      </label>
                      <label className="cc-field">
                        <span className="cc-label">Escalation Rules (one per line)</span>
                        <textarea className="cc-textarea" style={{ minHeight: 72 }} value={editEscalation} onChange={(e) => setEditEscalation(e.target.value)} />
                      </label>
                    </div>
                    <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>
                      <Save size={13} aria-hidden="true" /> Save Vertical Configuration
                    </button>
                  </form>
                )}
              </div>
            </>
          ) : (
            <EmptyStateCard
              title="Select a vertical"
              description="Choose a vertical from the registry to inspect its mission, rules, agents, and configuration."
            />
          )}
        </div>
      </div>
      {question}
    </div>
  );
}
