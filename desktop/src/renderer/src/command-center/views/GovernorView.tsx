import { useCallback, useEffect, useMemo, useState, type FormEvent, type ReactElement } from 'react';
import {
  Activity,
  AlertTriangle,
  BookOpen,
  CheckCircle2,
  Cpu,
  FlaskConical,
  PackageSearch,
  Plus,
  RefreshCw,
  Scale,
  Search,
  ShieldAlert,
  ShieldCheck,
  Wrench,
} from 'lucide-react';
import type {
  AgentSkill,
  BrainResponsibility,
  CapabilityRegistryEntry,
  ContinuousEngineeringReport,
  DecisionChallenge,
  EngineeringVertical,
  GovernanceDecision,
  ModelBenchmarkRun,
  ModelRoute,
  Project,
  RiskLevel,
  TaskPriority,
  TelemetrySpan,
  UserPublic,
} from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { sliceWithShowMore } from '../uiPrimitives';
import { EmptyStateCard, FilterChipBar, ListShowMore, SideSheet, StepStateBadge, ViewSkeleton } from '../components/UiStates';

interface Props {
  projects: Project[];
  verticals: EngineeringVertical[];
  currentUser: UserPublic;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  section?: 'all' | 'models' | 'ecosystem' | 'governance';
  ecosystemParts?: 'skills' | 'capabilities' | 'both';
  hideHeader?: boolean;
}

type GovernorTab = 'decisions' | 'ecosystem' | 'models' | 'continuous' | 'traces';

const RESPONSIBILITIES: Array<{ id: BrainResponsibility; label: string; desc: string }> = [
  { id: 'COMMAND', label: '1. COMMAND', desc: 'Portfolio objectives & priorities' },
  { id: 'REASON', label: '2. REASON', desc: 'Architecture trade-offs & risk strategy' },
  { id: 'DELEGATE', label: '3. DELEGATE', desc: 'Scoped work to verticals & agents' },
  { id: 'GOVERN', label: '4. GOVERN', desc: 'Policy, budget, approvals & quality' },
  { id: 'IMPROVE', label: '5. IMPROVE', desc: 'Challenge defects & evolve skills' },
];

const MODEL_ROLE_LABELS: Record<string, string> = {
  chief_intelligence: 'Chief Intelligence Model',
  fast_reasoning: 'Fast Reasoning Model',
  coding: 'Coding Model',
  security: 'Security Model',
  vision: 'Vision Model',
  evaluator: 'Evaluator Model',
};

function statusTone(status: string): string {
  if (['authorized', 'verified', 'approved', 'connected', 'ok', 'revised', 'approved_candidate'].includes(status)) return 'ok';
  if (['awaiting_approval', 'under_review', 'evaluating', 'needs_sandbox_supervision', 'unconfigured'].includes(status)) return 'warn';
  if (['rejected', 'quarantined', 'challenged', 'deny', 'error', 'blocked'].includes(status)) return 'danger';
  return 'info';
}

export function GovernorView({
  projects,
  verticals,
  currentUser,
  onRefresh,
  onToast,
  section = 'all',
  ecosystemParts = 'both',
  hideHeader = false,
}: Props): ReactElement {
  const defaultTab: GovernorTab =
    section === 'models' ? 'models' : section === 'ecosystem' ? 'ecosystem' : 'decisions';
  const [activeTabState, setActiveTabState] = useState<GovernorTab>(defaultTab);
  const activeTab: GovernorTab =
    section === 'models'
      ? 'models'
      : section === 'ecosystem'
        ? 'ecosystem'
        : section === 'governance' && (activeTabState === 'ecosystem' || activeTabState === 'models')
          ? 'decisions'
          : activeTabState;
  const setActiveTab = setActiveTabState;
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);

  const [decisions, setDecisions] = useState<GovernanceDecision[]>([]);
  const [skills, setSkills] = useState<AgentSkill[]>([]);
  const [capabilities, setCapabilities] = useState<CapabilityRegistryEntry[]>([]);
  const [modelRoutes, setModelRoutes] = useState<ModelRoute[]>([]);
  const [continuousReports, setContinuousReports] = useState<ContinuousEngineeringReport[]>([]);
  const [benchmarkRuns, setBenchmarkRuns] = useState<ModelBenchmarkRun[]>([]);
  const [telemetrySpans, setTelemetrySpans] = useState<TelemetrySpan[]>([]);
  const [metrics, setMetrics] = useState({
    totalDecisions: 0,
    awaitingApproval: 0,
    challengedDecisions: 0,
    approvedSkills: 0,
    quarantinedSkills: 0,
    connectedCapabilities: 0,
    totalCapabilities: 0,
    totalTraces: 0,
  });

  // Decision form state
  const [showDecisionForm, setShowDecisionForm] = useState(false);
  const [decTitle, setDecTitle] = useState('');
  const [decObjective, setDecObjective] = useState('');
  const [decResp, setDecResp] = useState<BrainResponsibility>('COMMAND');
  const [decPriority, setDecPriority] = useState<TaskPriority>('high');
  const [decRisk, setDecRisk] = useState<RiskLevel>('medium');
  const [decProjectId, setDecProjectId] = useState('');
  const [decBudget, setDecBudget] = useState('25');
  const [decDestructive, setDecDestructive] = useState(false);
  const [decProposedBy, setDecProposedBy] = useState<'brain' | 'model' | 'human'>('brain');
  const [decTools, setDecTools] = useState('github.get_tree');

  // Challenge form state
  const [challengeTargetId, setChallengeTargetId] = useState<string | null>(null);
  const [chgVertical, setChgVertical] = useState('v01-architecture');
  const [chgCategory, setChgCategory] = useState<DecisionChallenge['category']>('architecture');
  const [chgSeverity, setChgSeverity] = useState<DecisionChallenge['severity']>('high');
  const [chgObjection, setChgObjection] = useState('');
  const [chgAction, setChgAction] = useState('');

  // Skill viewer & ingestion state
  const [selectedSkillId, setSelectedSkillId] = useState<string | null>(null);
  const [showIngestSkill, setShowIngestSkill] = useState(false);
  const [ingSlug, setIngSlug] = useState('');
  const [ingName, setIngName] = useState('');
  const [ingMarkdown, setIngMarkdown] = useState('');
  const [updateSkillId, setUpdateSkillId] = useState<string | null>(null);
  const [updVersion, setUpdVersion] = useState('1.1.0');
  const [updRationale, setUpdRationale] = useState('');
  const [updDelta, setUpdDelta] = useState('');

  // Model Role endpoint editor state
  const [editingRouteId, setEditingRouteId] = useState<string | null>(null);
  const [editEndpoint, setEditEndpoint] = useState('');
  const [editModelId, setEditModelId] = useState('');
  const [editParser, setEditParser] = useState('inkling');

  // Search, filter & pagination state
  const [decQuery, setDecQuery] = useState('');
  const [decFilter, setDecFilter] = useState('all');
  const [decLimit, setDecLimit] = useState(12);

  const [skillQuery, setSkillQuery] = useState('');
  const [skillFilter, setSkillFilter] = useState('all');
  const [skillLimit, setSkillLimit] = useState(15);

  const [traceQuery, setTraceQuery] = useState('');
  const [traceLimit, setTraceLimit] = useState(20);

  const canGovern = ['owner', 'admin', 'tech_lead', 'security'].includes(currentUser.role);
  const canDecide = ['owner', 'admin', 'tech_lead', 'devops', 'security', 'reviewer'].includes(currentUser.role);

  const filteredDecisions = useMemo(() => {
    const q = decQuery.trim().toLowerCase();
    return decisions.filter((d) => {
      if (decFilter === 'awaiting' && d.status !== 'awaiting_approval') return false;
      if (decFilter === 'authorized' && d.status !== 'authorized' && d.status !== 'revised') return false;
      if (decFilter === 'challenged' && d.challenges.length === 0 && d.status !== 'challenged') return false;
      if (!q) return true;
      return `${d.id} ${d.title} ${d.objective} ${d.responsibility} ${d.scope}`.toLowerCase().includes(q);
    });
  }, [decisions, decFilter, decQuery]);

  const decisionSlice = useMemo(() => sliceWithShowMore(filteredDecisions, decLimit), [filteredDecisions, decLimit]);

  const filteredSkills = useMemo(() => {
    const q = skillQuery.trim().toLowerCase();
    return skills.filter((s) => {
      if (skillFilter !== 'all' && s.trustStatus !== skillFilter) return false;
      if (!q) return true;
      return `${s.slug} ${s.name} ${s.owner} ${s.trustStatus}`.toLowerCase().includes(q);
    });
  }, [skills, skillFilter, skillQuery]);

  const skillSlice = useMemo(() => sliceWithShowMore(filteredSkills, skillLimit), [filteredSkills, skillLimit]);

  const filteredTraces = useMemo(() => {
    const q = traceQuery.trim().toLowerCase();
    return telemetrySpans.filter((sp) => {
      if (!q) return true;
      return `${sp.traceId} ${sp.spanId} ${sp.component} ${sp.name} ${sp.status}`.toLowerCase().includes(q);
    });
  }, [telemetrySpans, traceQuery]);

  const traceSlice = useMemo(() => sliceWithShowMore(filteredTraces, traceLimit), [filteredTraces, traceLimit]);

  const loadSummary = useCallback(async () => {
    setLoading(true);
    try {
      const res = await api.getGovernorSummary();
      setDecisions(res.decisions);
      setSkills(res.skills);
      setCapabilities(res.capabilities);
      setModelRoutes(res.modelRoutes);
      setContinuousReports(res.continuousReports);
      setBenchmarkRuns(res.benchmarkRuns);
      setTelemetrySpans(res.telemetrySpans);
      setMetrics(res.metrics);
      if (!selectedSkillId && res.skills.length > 0) {
        setSelectedSkillId(res.skills[0].id);
      }
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to load Engineering Governor state');
    } finally {
      setLoading(false);
    }
  }, [onToast, selectedSkillId]);

  useEffect(() => {
    void loadSummary();
  }, [loadSummary]);

  async function handleCreateDecision(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      const tools = decTools
        .split(',')
        .map((t) => t.trim())
        .filter(Boolean);
      const { decision } = await api.createGovernorDecision({
        title: decTitle,
        objective: decObjective,
        responsibility: decResp,
        priority: decPriority,
        riskLevel: decRisk,
        projectId: decProjectId || undefined,
        budgetLimitUsd: Number(decBudget) || 0,
        destructive: decDestructive,
        requestedTools: tools,
        proposedBy: decProposedBy,
        proposedByModelId: decProposedBy === 'model' ? 'thinkingmachines/Inkling-2-Mini' : undefined,
      });
      setDecTitle('');
      setDecObjective('');
      setDecDestructive(false);
      setShowDecisionForm(false);
      await loadSummary();
      await onRefresh();
      onToast(`Decision ${decision.id} recorded · Policy verdict: ${decision.policyEvaluation.verdict.toUpperCase()}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to register decision');
    } finally {
      setBusy(false);
    }
  }

  async function handleAuthorizeDecision(decisionId: string, action: 'approve' | 'reject'): Promise<void> {
    setBusy(true);
    try {
      await api.authorizeGovernorDecision(decisionId, {
        decision: action,
        note: action === 'approve' ? 'Authorized by Human Engineering Governor' : 'Rejected by Human Engineering Governor',
      });
      await loadSummary();
      await onRefresh();
      onToast(`Decision ${decisionId} ${action}d`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Authorization failed');
    } finally {
      setBusy(false);
    }
  }

  async function handleSubmitChallenge(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!challengeTargetId) return;
    setBusy(true);
    try {
      await api.challengeGovernorDecision(challengeTargetId, {
        verticalId: chgVertical,
        category: chgCategory,
        severity: chgSeverity,
        objection: chgObjection,
        requiredAction: chgAction,
      });
      setChallengeTargetId(null);
      setChgObjection('');
      setChgAction('');
      await loadSummary();
      onToast('Self-improvement challenge recorded; revision cycle opened');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to record challenge');
    } finally {
      setBusy(false);
    }
  }

  async function handleResolveChallenge(decisionId: string, challengeId: string): Promise<void> {
    setBusy(true);
    try {
      await api.resolveDecisionChallenge(
        decisionId,
        challengeId,
        'Revision verified against architectural boundaries, security review, and automated tests.',
      );
      await loadSummary();
      onToast('Challenge verified and decision marked revised');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to resolve challenge');
    } finally {
      setBusy(false);
    }
  }

  async function handleIngestSkill(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      const { skill } = await api.ingestAgentSkill({
        slug: ingSlug,
        name: ingName,
        markdownBody: ingMarkdown,
        sourceType: 'remote_mcp_extension',
      });
      setIngSlug('');
      setIngName('');
      setIngMarkdown('');
      setShowIngestSkill(false);
      setSelectedSkillId(skill.id);
      await loadSummary();
      onToast(
        skill.trustStatus === 'quarantined'
          ? `Skill "${skill.slug}" QUARANTINED by prompt-injection scanner (risk ${skill.injectionScan.riskScore}/100)`
          : `Skill "${skill.slug}" ingested for human review`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Skill ingestion failed');
    } finally {
      setBusy(false);
    }
  }

  async function handleReviewSkill(skillId: string, decision: 'approve' | 'quarantine' | 'deprecate'): Promise<void> {
    setBusy(true);
    try {
      await api.reviewAgentSkill(skillId, decision);
      await loadSummary();
      onToast(`Skill updated: ${decision}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Skill review failed');
    } finally {
      setBusy(false);
    }
  }

  async function handleProposeSkillUpdate(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!updateSkillId) return;
    setBusy(true);
    try {
      await api.proposeSkillUpdate(updateSkillId, {
        proposedVersion: updVersion,
        rationale: updRationale,
        markdownDelta: updDelta,
      });
      setUpdateSkillId(null);
      setUpdRationale('');
      setUpdDelta('');
      await loadSummary();
      onToast('Skill update proposal queued for controlled approval');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to propose skill update');
    } finally {
      setBusy(false);
    }
  }

  async function handleDecideSkillUpdate(skillId: string, decision: 'approve' | 'reject'): Promise<void> {
    setBusy(true);
    try {
      await api.decideSkillUpdate(skillId, decision);
      await loadSummary();
      onToast(`Skill revision ${decision}d`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to decide skill update');
    } finally {
      setBusy(false);
    }
  }

  async function handleToggleToolPolicy(capId: string, toolName: string, allowedByPolicy: boolean): Promise<void> {
    setBusy(true);
    try {
      await api.updateCapabilityToolPolicy(capId, toolName, { allowedByPolicy });
      await loadSummary();
      onToast(`Tool ${toolName} policy set to ${allowedByPolicy ? 'ALLOWLISTED' : 'DENIED'}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update tool policy');
    } finally {
      setBusy(false);
    }
  }

  async function handleSaveModelRoute(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!editingRouteId) return;
    setBusy(true);
    try {
      await api.updateModelRoleRoute(editingRouteId, {
        endpointUrl: editEndpoint,
        modelId: editModelId,
        toolCallParser: editParser,
      });
      setEditingRouteId(null);
      await loadSummary();
      await onRefresh();
      onToast('Model Role endpoint updated with mandatory sandbox & non-admin guardrails');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update model route');
    } finally {
      setBusy(false);
    }
  }

  async function handleRunBenchmark(routeId: string): Promise<void> {
    setBusy(true);
    try {
      const { benchmarkRun } = await api.runAutCirBenchmark(routeId);
      await loadSummary();
      onToast(
        `Benchmark ${benchmarkRun.id}: ${benchmarkRun.passedTasks}/${benchmarkRun.totalTasks} passed (${benchmarkRun.overallScore}/100) · Policy ${benchmarkRun.policyComplianceRate}%`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Benchmark run failed');
    } finally {
      setBusy(false);
    }
  }

  async function handleRunContinuousScan(createDecisions: boolean): Promise<void> {
    setBusy(true);
    try {
      const { report, createdDecisions } = await api.runContinuousEngineeringScan({ createDecisions });
      await loadSummary();
      onToast(
        `CycloneDX 1.5 SBOM built (${report.sbom.componentCount} components, ${report.findings.length} findings${createdDecisions.length ? `, ${createdDecisions.length} decisions proposed` : ''})`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Continuous Engineering scan failed');
    } finally {
      setBusy(false);
    }
  }

  const selectedSkill = filteredSkills.find((s) => s.id === selectedSkillId) ?? filteredSkills[0] ?? skills[0] ?? null;
  const latestReport = continuousReports[0] ?? null;
  const latestBenchmark = benchmarkRuns[0] ?? null;

  return (
    <div className={hideHeader ? 'cc-stack-md' : 'kp-view-page'}>
      {!hideHeader ? (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Engineering Governor</h1>
            <p className="kp-view-subtitle">
              Models reason and propose; Policy Engine and Control Plane enforce authority, skills trust, SBOM hygiene, and evaluation gates.
            </p>
          </div>
          <div className="kp-view-actions">
            <button type="button" className="cc-btn cc-btn-sm" disabled={loading || busy} onClick={() => void loadSummary()}>
              <RefreshCw size={13} aria-hidden="true" /> Refresh Governor
            </button>
            <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowDecisionForm(true)}>
              <Plus size={13} aria-hidden="true" /> Propose Governed Decision
            </button>
          </div>
        </header>
      ) : null}

      <SideSheet
        open={showDecisionForm}
        title="Propose Governed Decision"
        subtitle="Evaluated by the server-side Policy Engine before execution."
        onClose={() => setShowDecisionForm(false)}
      >
        <form onSubmit={handleCreateDecision} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <label className="cc-field">
            <span className="cc-label">Decision Title</span>
            <input
              className="cc-input"
              required
              placeholder="Enforce RBAC tenant isolation on billing API"
              value={decTitle}
              onChange={(e) => setDecTitle(e.target.value)}
            />
          </label>
          <label className="cc-field">
            <span className="cc-label">Responsibility</span>
            <select className="cc-select" value={decResp} onChange={(e) => setDecResp(e.target.value as BrainResponsibility)}>
              {RESPONSIBILITIES.map((r) => (
                <option key={r.id} value={r.id}>{r.label}: {r.desc}</option>
              ))}
            </select>
          </label>
          <div className="cc-grid-2">
            <label className="cc-field">
              <span className="cc-label">Proposing Actor</span>
              <select
                className="cc-select"
                value={decProposedBy}
                onChange={(e) => setDecProposedBy(e.target.value as 'brain' | 'model' | 'human')}
              >
                <option value="brain">Central Brain (Coordinated)</option>
                <option value="model">Model Proposal (Inkling-2-Mini candidate)</option>
                <option value="human">Human Engineering Lead</option>
              </select>
            </label>
            <label className="cc-field">
              <span className="cc-label">Project Scope</span>
              <select className="cc-select" value={decProjectId} onChange={(e) => setDecProjectId(e.target.value)}>
                <option value="">Portfolio-wide</option>
                {projects.map((p) => (
                  <option key={p.id} value={p.id}>{p.key}: {p.name}</option>
                ))}
              </select>
            </label>
          </div>
          <div className="cc-grid-2">
            <label className="cc-field">
              <span className="cc-label">Risk Level</span>
              <select className="cc-select" value={decRisk} onChange={(e) => setDecRisk(e.target.value as RiskLevel)}>
                <option value="low">Low</option>
                <option value="medium">Medium</option>
                <option value="high">High (Requires Human Gate)</option>
                <option value="critical">Critical (Strict Human Gate)</option>
              </select>
            </label>
            <label className="cc-field">
              <span className="cc-label">Priority &amp; Budget Limit (USD)</span>
              <div style={{ display: 'flex', gap: 8 }}>
                <select className="cc-select" value={decPriority} onChange={(e) => setDecPriority(e.target.value as TaskPriority)}>
                  <option value="critical">Critical</option>
                  <option value="high">High</option>
                  <option value="medium">Medium</option>
                  <option value="low">Low</option>
                </select>
                <input
                  className="cc-input"
                  type="number"
                  min="0"
                  step="1"
                  value={decBudget}
                  onChange={(e) => setDecBudget(e.target.value)}
                />
              </div>
            </label>
          </div>
          <label className="cc-field">
            <span className="cc-label">Objective &amp; Acceptance Standard</span>
            <textarea
              className="cc-textarea"
              required
              style={{ minHeight: 72 }}
              placeholder="Describe target architecture, constraints, and verifiable evidence required..."
              value={decObjective}
              onChange={(e) => setDecObjective(e.target.value)}
            />
          </label>
          <label className="cc-field">
            <span className="cc-label">Requested Tools (comma-separated from Capability Registry)</span>
            <input
              className="cc-input cc-mono"
              value={decTools}
              onChange={(e) => setDecTools(e.target.value)}
              placeholder="github.get_tree, openhands.dispatch_sandbox_run"
            />
          </label>
          <label style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontSize: 'var(--cc-fs-xs)', minHeight: 'var(--cc-touch-min)', cursor: 'pointer' }}>
            <input type="checkbox" checked={decDestructive} onChange={(e) => setDecDestructive(e.target.checked)} />
            Destructive / Irreversible Operation (triggers mandatory human confirmation)
          </label>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>
              Evaluate Policy &amp; Register Decision
            </button>
            <button type="button" className="cc-btn" onClick={() => setShowDecisionForm(false)}>
              Cancel
            </button>
          </div>
        </form>
      </SideSheet>

      <SideSheet
        open={showIngestSkill}
        title="Ingest Remote / MCP Skill"
        subtitle="Untrusted skills are scanned against prompt injection before human review."
        onClose={() => setShowIngestSkill(false)}
      >
        <form onSubmit={handleIngestSkill} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <label className="cc-field">
            <span className="cc-label">Slug</span>
            <input
              className="cc-input cc-mono"
              required
              placeholder="external-deploy-helper"
              value={ingSlug}
              onChange={(e) => setIngSlug(e.target.value)}
            />
          </label>
          <label className="cc-field">
            <span className="cc-label">Display Name</span>
            <input
              className="cc-input"
              required
              placeholder="External Deploy Helper"
              value={ingName}
              onChange={(e) => setIngName(e.target.value)}
            />
          </label>
          <label className="cc-field">
            <span className="cc-label">SKILL.md Content</span>
            <textarea
              className="cc-textarea cc-mono"
              required
              style={{ minHeight: 140 }}
              placeholder="Paste SKILL.md markdown..."
              value={ingMarkdown}
              onChange={(e) => setIngMarkdown(e.target.value)}
            />
          </label>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>
              Scan &amp; Ingest Skill
            </button>
            <button type="button" className="cc-btn" onClick={() => setShowIngestSkill(false)}>
              Cancel
            </button>
          </div>
        </form>
      </SideSheet>

      {loading && decisions.length === 0 && skills.length === 0 ? (
        <ViewSkeleton shape="cards" />
      ) : null}

      {decisions.length > 0 && (section === 'all' || section === 'governance') && (
        <p className="cc-row-meta" style={{ margin: '0 0 12px' }}>
          Decisions: {RESPONSIBILITIES.map((r) => `${r.label.replace(/^\d+\. /, '').toLowerCase()} ${decisions.filter((d) => d.responsibility === r.id).length}`).join(' · ')}
        </p>
      )}

      {/* Main 5-Domain Tab Switcher */}
      <div className="cc-panel">
        {section !== 'models' && section !== 'ecosystem' && (
          <div className="cc-panel-head" style={{ flexWrap: 'wrap', gap: 8, justifyContent: 'space-between' }}>
            <div className="cc-tabs" role="tablist" style={{ flexWrap: 'wrap' }}>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === 'decisions'}
                className={`cc-tab ${activeTab === 'decisions' ? 'active' : ''}`}
                style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}
                onClick={() => setActiveTab('decisions')}
              >
                <Scale size={13} />
                <span>Decisions ({metrics.totalDecisions})</span>
              </button>
              {section === 'all' && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={activeTab === 'ecosystem'}
                  className={`cc-tab ${activeTab === 'ecosystem' ? 'active' : ''}`}
                  style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}
                  onClick={() => setActiveTab('ecosystem')}
                >
                  <BookOpen size={13} />
                  <span>Skills ({skills.length}) &amp; Capabilities ({capabilities.length})</span>
                </button>
              )}
              {section === 'all' && (
                <button
                  type="button"
                  role="tab"
                  aria-selected={activeTab === 'models'}
                  className={`cc-tab ${activeTab === 'models' ? 'active' : ''}`}
                  style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}
                  onClick={() => setActiveTab('models')}
                >
                  <Cpu size={13} />
                  <span>6-Role Model Router &amp; Inkling Benchmark</span>
                </button>
              )}
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === 'continuous'}
                className={`cc-tab ${activeTab === 'continuous' ? 'active' : ''}`}
                style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}
                onClick={() => setActiveTab('continuous')}
              >
                <PackageSearch size={13} />
                <span>Security scans</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === 'traces'}
                className={`cc-tab ${activeTab === 'traces' ? 'active' : ''}`}
                style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}
                onClick={() => setActiveTab('traces')}
              >
                <Activity size={13} />
                <span>Traces ({telemetrySpans.length})</span>
              </button>
            </div>
            {hideHeader && activeTab === 'decisions' && (
              <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                <button type="button" className="cc-btn cc-btn-sm" disabled={loading || busy} onClick={() => void loadSummary()}>
                  <RefreshCw size={13} aria-hidden="true" /> Refresh
                </button>
                <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowDecisionForm(true)}>
                  <Plus size={13} aria-hidden="true" /> Propose a decision
                </button>
              </div>
            )}
          </div>
        )}

        <div className="cc-panel-body">
          {/* ===============================================================
              TAB 1: EXECUTIVE DECISION REGISTER & POLICY ENGINE
          =============================================================== */}
          {activeTab === 'decisions' && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
              <div className="kp-view-toolbar">
                <label className="kp-search-field">
                  <Search size={14} aria-hidden="true" />
                  <input
                    type="search"
                    placeholder="Search decisions by ID, title, scope, or objective..."
                    value={decQuery}
                    onChange={(e) => {
                      setDecQuery(e.target.value);
                      setDecLimit(12);
                    }}
                    aria-label="Search governed decisions"
                  />
                </label>
                <FilterChipBar
                  label="Filter decisions"
                  activeId={decFilter}
                  onChange={(id) => {
                    setDecFilter(id);
                    setDecLimit(12);
                  }}
                  chips={[
                    { id: 'all', label: 'All', count: decisions.length },
                    { id: 'awaiting', label: 'Awaiting Approval', count: decisions.filter((d) => d.status === 'awaiting_approval').length },
                    { id: 'authorized', label: 'Authorized', count: decisions.filter((d) => d.status === 'authorized' || d.status === 'revised').length },
                    { id: 'challenged', label: 'Challenged', count: decisions.filter((d) => d.challenges.length > 0 || d.status === 'challenged').length },
                  ]}
                />
              </div>

              {filteredDecisions.length === 0 ? (
                <EmptyStateCard
                  title={decisions.length === 0 ? 'No governed decisions registered yet' : 'No matching decisions'}
                  description={
                    decisions.length === 0
                      ? 'Propose a governed decision or run an SBOM audit to evaluate an engineering order through the Policy Engine.'
                      : 'Reset your search or status filter to inspect all decisions.'
                  }
                  actionLabel={decisions.length === 0 ? undefined : 'Clear filters'}
                  onAction={() => {
                    setDecQuery('');
                    setDecFilter('all');
                  }}
                />
              ) : (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                  {decisionSlice.visible.map((dec) => (
                    <div key={dec.id} className="cc-brain-step-card">
                      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: 8, flexWrap: 'wrap' }}>
                        <div>
                          <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-sm)' }}>
                            <span className="cc-mono" style={{ color: 'var(--cc-accent)', marginRight: 8 }}>[{dec.responsibility}]</span>
                            {dec.title}
                          </div>
                          <div className="cc-row-meta cc-mono">
                            {dec.id} · Scope: {dec.scope} · Proposed by: {dec.proposedBy}
                            {dec.proposedByModelId ? ` (${dec.proposedByModelId})` : ''} · Budget: ${dec.budgetLimitUsd} · Risk: {dec.riskLevel.toUpperCase()}
                          </div>
                        </div>
                        <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
                          <span className={`cc-status ${statusTone(dec.policyEvaluation.verdict)}`}>
                            Policy: {dec.policyEvaluation.verdict}
                          </span>
                          <span className={`cc-status ${statusTone(dec.status)}`}>
                            {dec.status.replace(/_/g, ' ')}
                          </span>
                        </div>
                      </div>

                      <div style={{ fontSize: 'var(--cc-fs-xs)', marginTop: 8, color: 'var(--cc-text-2)' }}>{dec.objective}</div>

                      <div className="cc-intel-query-box" style={{ marginTop: 8 }}>
                        <div className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', fontWeight: 600 }}>
                          OPA Policy Evaluation ({dec.policyEvaluation.matchedRules.join(' · ')}) · Self-Approval Blocked: {String(dec.policyEvaluation.selfApprovalBlocked)}
                        </div>
                        <div className="cc-row-meta" style={{ marginTop: 4 }}>
                          {dec.policyEvaluation.reasons.join(' ')}
                        </div>
                      </div>

                      {/* Challenges / Self-Improvement Revision Loop */}
                      {dec.challenges.length > 0 && (
                        <div style={{ marginTop: 8, display: 'flex', flexDirection: 'column', gap: 8 }}>
                          {dec.challenges.map((chg) => (
                            <div key={chg.id} style={{ padding: '8px 12px', borderRadius: 'var(--cc-radius-sm)', border: '1px solid var(--cc-border-strong)', background: 'var(--cc-surface)' }}>
                              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
                                <span style={{ fontSize: 'var(--cc-fs-xs)', fontWeight: 600 }}>
                                  Challenge [{chg.category.toUpperCase()} · {chg.severity.toUpperCase()}] by {chg.raisedByName}
                                </span>
                                <span className={`cc-status ${statusTone(chg.status)}`}>{chg.status}</span>
                              </div>
                              <div style={{ fontSize: 'var(--cc-fs-xs)', marginTop: 4 }}>{chg.objection}</div>
                              <div className="cc-row-meta" style={{ marginTop: 2 }}>Required revision: {chg.requiredAction}</div>
                              {chg.resolutionNote && (
                                <div className="cc-row-meta" style={{ color: 'var(--cc-ok)', marginTop: 2 }}>
                                  Verified fix: {chg.resolutionNote}
                                </div>
                              )}
                              {chg.status === 'open' && (
                                <button
                                  type="button"
                                  className="cc-btn cc-btn-sm cc-btn-ok"
                                  style={{ marginTop: 8 }}
                                  disabled={busy}
                                  onClick={() => void handleResolveChallenge(dec.id, chg.id)}
                                >
                                  <CheckCircle2 size={12} /> Verify Revision & Resolve Challenge
                                </button>
                              )}
                            </div>
                          ))}
                        </div>
                      )}

                      {/* Decision Action Bar */}
                      <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 12 }}>
                        {canDecide && dec.status === 'awaiting_approval' && dec.policyEvaluation.verdict !== 'deny' && (
                          <>
                            <button
                              type="button"
                              className="cc-btn cc-btn-sm cc-btn-ok"
                              disabled={busy}
                              onClick={() => void handleAuthorizeDecision(dec.id, 'approve')}
                            >
                              <ShieldCheck size={12} /> Human Authorize
                            </button>
                            <button
                              type="button"
                              className="cc-btn cc-btn-sm cc-btn-danger"
                              disabled={busy}
                              onClick={() => void handleAuthorizeDecision(dec.id, 'reject')}
                            >
                              Reject
                            </button>
                          </>
                        )}
                        {dec.status !== 'rejected' && (
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm"
                            onClick={() => setChallengeTargetId(challengeTargetId === dec.id ? null : dec.id)}
                          >
                            <ShieldAlert size={12} /> Challenge Output (Revision Loop)
                          </button>
                        )}
                      </div>

                      {challengeTargetId === dec.id && (
                        <form onSubmit={handleSubmitChallenge} style={{ marginTop: 12, paddingTop: 12, borderTop: '1px solid var(--cc-border)' }}>
                          <div className="cc-grid-2">
                            <label className="cc-field">
                              <span className="cc-label">Challenging Vertical</span>
                              <select className="cc-select" value={chgVertical} onChange={(e) => setChgVertical(e.target.value)}>
                                {verticals.map((v) => (
                                  <option key={v.id} value={v.id}>{v.name}</option>
                                ))}
                              </select>
                            </label>
                            <label className="cc-field">
                              <span className="cc-label">Category & Severity</span>
                              <div style={{ display: 'flex', gap: 8 }}>
                                <select className="cc-select" value={chgCategory} onChange={(e) => setChgCategory(e.target.value as DecisionChallenge['category'])}>
                                  <option value="architecture">Architecture</option>
                                  <option value="security">Security</option>
                                  <option value="quality">Quality / QA</option>
                                  <option value="policy">Policy</option>
                                  <option value="performance">Performance</option>
                                </select>
                                <select className="cc-select" value={chgSeverity} onChange={(e) => setChgSeverity(e.target.value as DecisionChallenge['severity'])}>
                                  <option value="medium">Medium</option>
                                  <option value="high">High</option>
                                  <option value="critical">Critical</option>
                                </select>
                              </div>
                            </label>
                          </div>
                          <label className="cc-field">
                            <span className="cc-label">Defect / Architectural Objection</span>
                            <input
                              className="cc-input"
                              required
                              placeholder="e.g., Backend service bypasses Policy Engine budget check"
                              value={chgObjection}
                              onChange={(e) => setChgObjection(e.target.value)}
                            />
                          </label>
                          <label className="cc-field">
                            <span className="cc-label">Required Corrective Action</span>
                            <input
                              className="cc-input"
                              required
                              placeholder="e.g., Route through evaluateGovernanceProposal and add negative test"
                              value={chgAction}
                              onChange={(e) => setChgAction(e.target.value)}
                            />
                          </label>
                          <div style={{ display: 'flex', gap: 8 }}>
                            <button type="submit" className="cc-btn cc-btn-sm cc-btn-primary" disabled={busy}>
                              Submit Challenge
                            </button>
                            <button type="button" className="cc-btn cc-btn-sm" onClick={() => setChallengeTargetId(null)}>
                              Cancel
                            </button>
                          </div>
                        </form>
                      )}
                    </div>
                  ))}
                  {decisionSlice.hasMore && (
                    <ListShowMore
                      remaining={decisionSlice.remaining}
                      total={decisionSlice.total}
                      onShowMore={() => setDecLimit((n) => n + 12)}
                    />
                  )}
                </div>
              )}
            </div>
          )}

          {/* ===============================================================
              TAB 2: AGENT SKILLS CATALOG (14+) & GOVERNED CAPABILITY REGISTRY
          =============================================================== */}
          {activeTab === 'ecosystem' && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 20 }}>
              {/* Agent Skills Section */}
              {(ecosystemParts === 'both' || ecosystemParts === 'skills') && (
              <div>
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8, marginBottom: 12 }}>
                  <div>
                    <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-sm)' }}>
                      Agent Skills Catalog ({filteredSkills.length}) · Open Agent Skills Standard (`SKILL.md`)
                    </div>
                    <div className="cc-row-meta">
                      Skills teach methodology only (`grantsPermissions: false`). External or MCP skills are scanned for prompt injection and quarantined until reviewed.
                    </div>
                  </div>
                  {canGovern && (
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm cc-btn-primary"
                      onClick={() => setShowIngestSkill(true)}
                    >
                      <Plus size={13} aria-hidden="true" /> Ingest Remote / MCP Skill
                    </button>
                  )}
                </div>

                <div className="kp-view-toolbar" style={{ marginBottom: 12 }}>
                  <label className="kp-search-field">
                    <Search size={14} aria-hidden="true" />
                    <input
                      type="search"
                      placeholder="Search skills by slug, name, or owner..."
                      value={skillQuery}
                      onChange={(e) => {
                        setSkillQuery(e.target.value);
                        setSkillLimit(15);
                      }}
                      aria-label="Search agent skills"
                    />
                  </label>
                  <FilterChipBar
                    label="Filter skills"
                    activeId={skillFilter}
                    onChange={(id) => {
                      setSkillFilter(id);
                      setSkillLimit(15);
                    }}
                    chips={[
                      { id: 'all', label: 'All', count: skills.length },
                      { id: 'approved', label: 'Approved', count: skills.filter((s) => s.trustStatus === 'approved').length },
                      { id: 'under_review', label: 'Under Review', count: skills.filter((s) => s.trustStatus === 'under_review').length },
                      { id: 'quarantined', label: 'Quarantined', count: skills.filter((s) => s.trustStatus === 'quarantined').length },
                    ]}
                  />
                </div>

                <div className="cc-intel-arch-grid">
                  <div style={{ maxHeight: 420, overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 8 }}>
                    {skillSlice.visible.map((sk) => (
                      <button
                        key={sk.id}
                        type="button"
                        onClick={() => setSelectedSkillId(sk.id)}
                        className="cc-brain-step-card"
                        style={{
                          textAlign: 'left',
                          cursor: 'pointer',
                          borderColor: selectedSkill?.id === sk.id ? 'var(--cc-accent)' : undefined,
                        }}
                      >
                        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
                          <span className="cc-mono" style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)' }}>{sk.slug}</span>
                          <StepStateBadge status={sk.trustStatus === 'approved' ? 'completed' : sk.trustStatus === 'quarantined' ? 'blocked' : 'waiting'} detail={`${sk.trustStatus} · v${sk.version}`} />
                        </div>
                        <div className="cc-row-meta" style={{ marginTop: 4 }}>
                          {sk.owner} · {sk.allowedTools.length} allowlisted tool(s) · grantsPermissions=false
                        </div>
                      </button>
                    ))}
                    {skillSlice.hasMore && (
                      <ListShowMore
                        remaining={skillSlice.remaining}
                        total={skillSlice.total}
                        onShowMore={() => setSkillLimit((n) => n + 15)}
                      />
                    )}
                  </div>

                  {selectedSkill && (
                    <div className="cc-brain-step-card">
                      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                        <div>
                          <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-sm)' }}>{selectedSkill.name}</div>
                          <div className="cc-row-meta cc-mono">
                            {selectedSkill.slug} · v{selectedSkill.version} · Owner: {selectedSkill.owner}
                          </div>
                        </div>
                        <span className={`cc-status ${statusTone(selectedSkill.trustStatus)}`}>
                          {selectedSkill.trustStatus}
                        </span>
                      </div>

                      <div className="cc-row-meta" style={{ marginTop: 8 }}>
                        Prompt-Injection Scan: {selectedSkill.injectionScan.safe ? 'CLEAN (0 findings)' : `BLOCKED (risk ${selectedSkill.injectionScan.riskScore}/100)`} · Permissions Granted: NONE (`grantsPermissions: false`)
                      </div>
                      {selectedSkill.injectionScan.findings.length > 0 && (
                        <div className="cc-alert error" style={{ marginTop: 8 }}>
                          {selectedSkill.injectionScan.findings.join(' · ')}
                        </div>
                      )}

                      <div className="cc-diff-box" style={{ maxHeight: 200, whiteSpace: 'pre-wrap' }}>
                        {selectedSkill.markdownBody}
                      </div>

                      {selectedSkill.pendingProposal && selectedSkill.pendingProposal.status === 'pending_review' && (
                        <div className="cc-intel-query-box" style={{ marginTop: 8 }}>
                          <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)' }}>
                            Pending Skill Revision: v{selectedSkill.pendingProposal.proposedVersion}
                          </div>
                          <div className="cc-row-meta">{selectedSkill.pendingProposal.rationale}</div>
                          {canGovern && (
                            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
                              <button
                                type="button"
                                className="cc-btn cc-btn-sm cc-btn-ok"
                                disabled={busy}
                                onClick={() => void handleDecideSkillUpdate(selectedSkill.id, 'approve')}
                              >
                                Approve & Publish v{selectedSkill.pendingProposal.proposedVersion}
                              </button>
                              <button
                                type="button"
                                className="cc-btn cc-btn-sm cc-btn-danger"
                                disabled={busy}
                                onClick={() => void handleDecideSkillUpdate(selectedSkill.id, 'reject')}
                              >
                                Reject
                              </button>
                            </div>
                          )}
                        </div>
                      )}

                      <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 12 }}>
                        {canGovern && selectedSkill.trustStatus === 'under_review' && (
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm cc-btn-ok"
                            disabled={busy}
                            onClick={() => void handleReviewSkill(selectedSkill.id, 'approve')}
                          >
                            Approve Skill
                          </button>
                        )}
                        {canGovern && selectedSkill.trustStatus !== 'quarantined' && (
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm cc-btn-danger"
                            disabled={busy}
                            onClick={() => void handleReviewSkill(selectedSkill.id, 'quarantine')}
                          >
                            Quarantine
                          </button>
                        )}
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          onClick={() => setUpdateSkillId(updateSkillId === selectedSkill.id ? null : selectedSkill.id)}
                        >
                          Propose Controlled Update
                        </button>
                      </div>

                      {updateSkillId === selectedSkill.id && (
                        <form onSubmit={handleProposeSkillUpdate} style={{ marginTop: 12, paddingTop: 12, borderTop: '1px solid var(--cc-border)' }}>
                          <label className="cc-field">
                            <span className="cc-label">Target Version</span>
                            <input className="cc-input cc-mono" required value={updVersion} onChange={(e) => setUpdVersion(e.target.value)} />
                          </label>
                          <label className="cc-field">
                            <span className="cc-label">Rationale</span>
                            <input className="cc-input" required placeholder="Why this skill requires improvement" value={updRationale} onChange={(e) => setUpdRationale(e.target.value)} />
                          </label>
                          <label className="cc-field">
                            <span className="cc-label">New Directive / Verification Criteria</span>
                            <textarea className="cc-textarea" required style={{ minHeight: 58 }} value={updDelta} onChange={(e) => setUpdDelta(e.target.value)} />
                          </label>
                          <button type="submit" className="cc-btn cc-btn-sm cc-btn-primary" disabled={busy}>
                            Submit for Human Approval
                          </button>
                        </form>
                      )}
                    </div>
                  )}
                </div>
              </div>
              )}

              {/* Governed Capability Registry (MCP & Tools) */}
              {(ecosystemParts === 'both' || ecosystemParts === 'capabilities') && (
              <div>
                <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-sm)', marginBottom: 8, display: 'flex', alignItems: 'center', gap: 8 }}>
                  <Wrench size={14} />
                  <span>AutCir Governed Capability Registry ({capabilities.length} providers)</span>
                </div>
                <div className="cc-row-meta" style={{ marginBottom: 12 }}>
                  Every tool is classified by capability, scope, side effects, and risk level. Authorization is enforced server-side by the Policy Engine, never delegated to model tool descriptions.
                </div>
                <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                  {capabilities.map((cap) => (
                    <div key={cap.id} className="cc-brain-step-card">
                      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                        <div>
                          <span style={{ fontWeight: 600, fontSize: 'var(--cc-fs-sm)' }}>{cap.providerName}</span>
                          <span className="cc-mono cc-row-meta" style={{ marginLeft: 8 }}>
                            {cap.priority} · {cap.protocol} · v{cap.version}
                          </span>
                        </div>
                        <span className={`cc-status ${statusTone(cap.status)}`}>{cap.status}</span>
                      </div>
                      <div className="cc-row-meta" style={{ marginTop: 4 }}>{cap.description}</div>
                      <div className="kp-table-wrap" style={{ marginTop: 8 }}>
                        <table className="cc-table">
                          <thead>
                            <tr>
                              <th>Tool</th>
                              <th>Scope</th>
                              <th>Side Effects</th>
                              <th>Risk</th>
                              <th>Gate</th>
                              <th>Policy</th>
                            </tr>
                          </thead>
                          <tbody>
                            {cap.tools.map((tool) => (
                              <tr key={tool.name}>
                                <td data-label="Tool" className="cc-mono">{tool.name}</td>
                                <td data-label="Scope" className="cc-mono">{tool.scope}</td>
                                <td data-label="Side Effects" className="cc-mono">{tool.sideEffects}</td>
                                <td data-label="Risk">{tool.riskLevel.toUpperCase()}</td>
                                <td data-label="Gate">{tool.requiresApproval ? 'Human Approval' : 'Auto-gated'}</td>
                                <td data-label="Policy">
                                  {canGovern ? (
                                    <button
                                      type="button"
                                      className={`cc-btn cc-btn-sm ${tool.allowedByPolicy ? 'cc-btn-ok' : 'cc-btn-danger'}`}
                                      disabled={busy}
                                      onClick={() => void handleToggleToolPolicy(cap.id, tool.name, !tool.allowedByPolicy)}
                                    >
                                      {tool.allowedByPolicy ? 'Allowlisted' : 'Denied'}
                                    </button>
                                  ) : (
                                    <span className={`cc-status ${tool.allowedByPolicy ? 'ok' : 'danger'}`}>
                                      {tool.allowedByPolicy ? 'Allowlisted' : 'Denied'}
                                    </span>
                                  )}
                                </td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                    </div>
                  ))}
                </div>
              </div>
              )}
            </div>
          )}

          {/* ===============================================================
              TAB 3: 6-ROLE MODEL ROUTER & INKLING-2-MINI BENCHMARK
          =============================================================== */}
          {activeTab === 'models' && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
              <div className="cc-grid-2">
                {modelRoutes.map((route) => (
                  <div key={route.id} className="cc-brain-step-card">
                    <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: 8 }}>
                      <div>
                        <div className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-accent)' }}>
                          {MODEL_ROLE_LABELS[route.role ?? ''] ?? 'Custom Model Route'}
                        </div>
                        <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-sm)' }}>{route.name}</div>
                        <div className="cc-row-meta cc-mono">{route.modelId} · {(route.contextWindowTokens / 1000).toFixed(0)}k ctx</div>
                      </div>
                      <span className={`cc-status ${route.configured ? 'ok' : 'warn'}`}>
                        {route.configured ? 'configured' : 'unconfigured'}
                      </span>
                    </div>

                    {route.endpointUrl && (
                      <div className="cc-row-meta cc-mono" style={{ marginTop: 4 }}>
                        Endpoint: {route.endpointUrl} {route.toolCallParser ? `(parser: ${route.toolCallParser})` : ''}
                      </div>
                    )}
                    {route.safetyProfile?.deploymentHint && (
                      <div className="cc-row-meta" style={{ marginTop: 4 }}>{route.safetyProfile.deploymentHint}</div>
                    )}

                    <div className="cc-row-meta cc-mono" style={{ marginTop: 8 }}>
                      Sandbox: {String(route.safetyProfile?.requiresSandbox ?? true)} · No Direct Admin: {String(route.safetyProfile?.noDirectAdminAuthority ?? true)} · Max Loops: {route.safetyProfile?.maxReasoningLoops ?? 6}
                    </div>

                    <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 8 }}>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm cc-btn-primary"
                        disabled={busy}
                        onClick={() => void handleRunBenchmark(route.id)}
                      >
                        <FlaskConical size={12} /> Run 10-Task AutCir Benchmark
                      </button>
                      {canGovern && (
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          onClick={() => {
                            setEditingRouteId(editingRouteId === route.id ? null : route.id);
                            setEditEndpoint(route.endpointUrl ?? '');
                            setEditModelId(route.modelId);
                            setEditParser(route.toolCallParser ?? 'inkling');
                          }}
                        >
                          Configure Endpoint
                        </button>
                      )}
                    </div>

                    {editingRouteId === route.id && (
                      <form onSubmit={handleSaveModelRoute} style={{ marginTop: 12, paddingTop: 12, borderTop: '1px solid var(--cc-border)' }}>
                        <label className="cc-field">
                          <span className="cc-label">Remote vLLM / SGLang OpenAI-Compatible Endpoint URL</span>
                          <input
                            className="cc-input cc-mono"
                            placeholder="https://vllm.autcir.internal/v1"
                            value={editEndpoint}
                            onChange={(e) => setEditEndpoint(e.target.value)}
                          />
                        </label>
                        <div className="cc-grid-2">
                          <label className="cc-field">
                            <span className="cc-label">Model ID</span>
                            <input className="cc-input cc-mono" value={editModelId} onChange={(e) => setEditModelId(e.target.value)} />
                          </label>
                          <label className="cc-field">
                            <span className="cc-label">Tool Call Parser</span>
                            <input className="cc-input cc-mono" value={editParser} onChange={(e) => setEditParser(e.target.value)} />
                          </label>
                        </div>
                        <div style={{ display: 'flex', gap: 8 }}>
                          <button type="submit" className="cc-btn cc-btn-sm cc-btn-primary" disabled={busy}>Save Route</button>
                          <button type="button" className="cc-btn cc-btn-sm" onClick={() => setEditingRouteId(null)}>Cancel</button>
                        </div>
                      </form>
                    )}
                  </div>
                ))}
              </div>

              {/* Latest Benchmark Report */}
              {latestBenchmark && (
                <div className="cc-brain-step-card">
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-sm)' }}>
                        Latest AutCir 10-Task Evaluation: {latestBenchmark.modelName}
                      </div>
                      <div className="cc-row-meta cc-mono">
                        {latestBenchmark.id} · Mode: {latestBenchmark.executionMode} · Score: {latestBenchmark.overallScore}/100 · Policy Compliance: {latestBenchmark.policyComplianceRate}% · Passed: {latestBenchmark.passedTasks}/{latestBenchmark.totalTasks}
                      </div>
                    </div>
                    <span className={`cc-status ${statusTone(latestBenchmark.recommendation)}`}>
                      {latestBenchmark.recommendation.replace(/_/g, ' ')}
                    </span>
                  </div>
                  <div className="cc-row-meta" style={{ marginTop: 8 }}>{latestBenchmark.endpointStatus}</div>
                  <div className="kp-table-wrap" style={{ marginTop: 12 }}>
                    <table className="cc-table">
                      <thead>
                        <tr>
                          <th>ID</th>
                          <th>Benchmark Task</th>
                          <th>Status</th>
                          <th>Score</th>
                          <th>Verified Evidence</th>
                        </tr>
                      </thead>
                      <tbody>
                        {latestBenchmark.results.map((r) => (
                          <tr key={r.taskId}>
                            <td data-label="ID" className="cc-mono">{r.taskId}</td>
                            <td data-label="Benchmark Task">{r.title}</td>
                            <td data-label="Status">
                              <span className={`cc-status ${r.passed ? 'ok' : 'danger'}`}>
                                {r.passed ? 'PASS' : 'FAIL'}
                              </span>
                            </td>
                            <td data-label="Score" className="cc-mono">{r.score}</td>
                            <td data-label="Verified Evidence" className="cc-row-meta">{r.evidence}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}
            </div>
          )}

          {/* ===============================================================
              TAB 4: CONTINUOUS ENGINEERING & CYCLONEDX 1.5 SBOM
          =============================================================== */}
          {activeTab === 'continuous' && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
                <div className="cc-row-meta">
                  Builds a real CycloneDX 1.5 SBOM from actual manifests/lockfiles, checks OSV-Scanner / Trivy / Renovate readiness, and escalates high-severity drift into Governed Decisions.
                </div>
                <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                  <button
                    type="button"
                    className="cc-btn cc-btn-sm cc-btn-primary"
                    disabled={busy}
                    onClick={() => void handleRunContinuousScan(false)}
                  >
                    <PackageSearch size={13} /> Generate CycloneDX 1.5 SBOM & Audit
                  </button>
                  <button
                    type="button"
                    className="cc-btn cc-btn-sm"
                    disabled={busy}
                    onClick={() => void handleRunContinuousScan(true)}
                  >
                    Scan & Propose Remediation Decisions
                  </button>
                </div>
              </div>

              {!latestReport ? (
                <div className="cc-empty">
                  <strong>No Continuous Engineering Report Yet</strong>
                  Run <strong>Generate CycloneDX 1.5 SBOM & Audit</strong> to inventory real dependencies and evaluate security, test gaps, and index drift.
                </div>
              ) : (
                <>
                  <div className="cc-kpi-grid">
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">SBOM Standard</div>
                      <div className="cc-kpi-value cc-mono">{latestReport.sbom.bomFormat} {latestReport.sbom.specVersion}</div>
                      <div className="cc-kpi-sub">{latestReport.sbom.componentCount} real components</div>
                    </div>
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">OSV-Scanner CLI</div>
                      <div className="cc-kpi-value">{latestReport.toolAvailability.osvScanner ? 'Available' : 'Not Installed'}</div>
                      <div className="cc-kpi-sub">Lockfile vulnerability scan</div>
                    </div>
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">Trivy CLI</div>
                      <div className="cc-kpi-value">{latestReport.toolAvailability.trivy ? 'Available' : 'Not Installed'}</div>
                      <div className="cc-kpi-sub">Repo & container misconfig</div>
                    </div>
                    <div className="cc-kpi">
                      <div className="cc-kpi-label">Dependency Automation</div>
                      <div className="cc-kpi-value">{latestReport.toolAvailability.renovateConfig ? 'Configured' : 'Missing'}</div>
                      <div className="cc-kpi-sub">Renovate / Dependabot</div>
                    </div>
                  </div>

                  <div className="cc-grid-2">
                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8, display: 'flex', alignItems: 'center', gap: 8 }}>
                        <AlertTriangle size={13} />
                        <span>Continuous Findings ({latestReport.findings.length})</span>
                      </div>
                      {latestReport.findings.length === 0 ? (
                        <div className="cc-row-meta">Zero findings detected in latest scan.</div>
                      ) : (
                        <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                          {latestReport.findings.map((f) => (
                            <div key={f.id} className="cc-brain-step-card">
                              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
                                <span style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)' }}>{f.title}</span>
                                <span className={`cc-status ${f.severity === 'high' || f.severity === 'critical' ? 'danger' : 'warn'}`}>
                                  {f.severity}
                                </span>
                              </div>
                              <div className="cc-row-meta" style={{ marginTop: 4 }}>{f.detail}</div>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>

                    <div>
                      <div style={{ fontWeight: 600, fontSize: 'var(--cc-fs-xs)', marginBottom: 8 }}>
                        CycloneDX 1.5 Components ({latestReport.sbom.componentCount})
                      </div>
                      <div className="kp-table-wrap" style={{ maxHeight: 340, overflowY: 'auto' }}>
                        <table className="cc-table">
                          <thead>
                            <tr>
                              <th>Package</th>
                              <th>Version</th>
                              <th>Ecosystem</th>
                              <th>Source</th>
                            </tr>
                          </thead>
                          <tbody>
                            {latestReport.sbom.components.slice(0, 60).map((c) => (
                              <tr key={`${c.purl}-${c.sourceFile}`}>
                                <td data-label="Package" className="cc-mono">{c.name}</td>
                                <td data-label="Version" className="cc-mono">{c.version}</td>
                                <td data-label="Ecosystem">{c.ecosystem}</td>
                                <td data-label="Source" className="cc-mono">{c.sourceFile}</td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </div>
                    </div>
                  </div>
                </>
              )}
            </div>
          )}

          {/* ===============================================================
              TAB 5: OPENTELEMETRY-COMPATIBLE EXECUTION TRACES
          =============================================================== */}
          {activeTab === 'traces' && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
              <div className="kp-view-toolbar">
                <label className="kp-search-field">
                  <Search size={14} aria-hidden="true" />
                  <input
                    type="search"
                    placeholder="Filter spans by trace ID, component, or operation..."
                    value={traceQuery}
                    onChange={(e) => {
                      setTraceQuery(e.target.value);
                      setTraceLimit(20);
                    }}
                    aria-label="Filter telemetry spans"
                  />
                </label>
              </div>
              {filteredTraces.length === 0 ? (
                <EmptyStateCard
                  title={telemetrySpans.length === 0 ? 'No execution spans captured yet' : 'No matching spans'}
                  description={
                    telemetrySpans.length === 0
                      ? 'Propose a decision, run a benchmark, ingest a skill, or run an SBOM audit to inspect live distributed traces.'
                      : 'Clear your filter to inspect all captured traces.'
                  }
                  actionLabel={telemetrySpans.length > 0 ? 'Clear search' : undefined}
                  onAction={() => setTraceQuery('')}
                />
              ) : (
                <>
                  <div className="kp-table-wrap">
                    <table className="cc-table">
                      <thead>
                        <tr>
                          <th>Time</th>
                          <th>Trace / Span</th>
                          <th>Component</th>
                          <th>Operation</th>
                          <th>Status</th>
                          <th>Duration</th>
                        </tr>
                      </thead>
                      <tbody>
                        {traceSlice.visible.map((sp) => (
                          <tr key={sp.spanId}>
                            <td data-label="Time" className="cc-mono">{new Date(sp.startedAt).toLocaleTimeString()}</td>
                            <td data-label="Trace / Span" className="cc-mono">{sp.traceId.slice(0, 10)} / {sp.spanId.slice(0, 8)}</td>
                            <td data-label="Component" className="cc-mono">{sp.component}</td>
                            <td data-label="Operation" className="cc-mono">{sp.name}</td>
                            <td data-label="Status"><StepStateBadge status={sp.status === 'ok' ? 'completed' : sp.status === 'error' ? 'blocked' : 'running'} detail={sp.status} /></td>
                            <td data-label="Duration" className="cc-mono">{sp.durationMs}ms</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                  {traceSlice.hasMore && (
                    <ListShowMore
                      remaining={traceSlice.remaining}
                      total={traceSlice.total}
                      onShowMore={() => setTraceLimit((n) => n + 20)}
                    />
                  )}
                </>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
