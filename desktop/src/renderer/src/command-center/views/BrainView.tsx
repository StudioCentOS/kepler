import { useCallback, useEffect, useState, type FormEvent, type ReactElement } from 'react';
import {
  CheckCircle2,
  ClipboardCheck,
  FileDiff,
  FolderGit2,
  GitBranch,
  Pause,
  Play,
  Plus,
  Rocket,
  RotateCcw,
  Send,
  ShieldAlert,
  ShieldCheck,
  Square,
  Trash2,
} from 'lucide-react';
import type {
  Agent,
  Approval,
  BrainSession,
  CollaborationArtifactKind,
  EngineeringVertical,
  EvidenceKind,
  ExecutionWorkspace,
  MemoryEntry,
  ModelRoute,
  OrchestrationMode,
  OrchestrationPlan,
  OrchestrationStep,
  Project,
  ProjectContextBundle,
  ReviewReport,
  Repository,
  SchedulerConfig,
  UserPublic,
} from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { removal } from '../installSummary';
import { MarkdownView } from '../MarkdownView';
import { EmptyStateCard, SideSheet, StepStateBadge, ViewSkeleton } from '../components/UiStates';

interface BrainViewProps {
  sessions: BrainSession[];
  initialProjectId?: string;
  initialSessionId?: string;
  plans: OrchestrationPlan[];
  verticals: EngineeringVertical[];
  projects: Project[];
  repositories: Repository[];
  agents: Agent[];
  approvals: Approval[];
  memoryEntries: MemoryEntry[];
  modelRoutes: ModelRoute[];
  currentUser: UserPublic;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  onNavigate: (view: string) => void;
  onWorkflowBrief: (projectId: string, text: string) => void;
}

const WORKFLOW_STAGES: Array<{ id: string; label: string }> = [
  { id: 'planning', label: 'Planning' },
  { id: 'approval', label: 'Approval' },
  { id: 'execution', label: 'Execution' },
  { id: 'review', label: 'Review' },
  { id: 'completion', label: 'Completion' },
];

const DELIVERY_STAGES: Array<{ id: NonNullable<OrchestrationPlan['deliveryState']>; label: string }> = [
  { id: 'completed', label: 'Completed' },
  { id: 'verified', label: 'Verified' },
  { id: 'approved', label: 'Approved' },
  { id: 'delivered', label: 'Delivered' },
];

const DELIVERY_ORDER: Record<string, number> = {
  in_progress: 0,
  completed: 1,
  verified: 2,
  approved: 3,
  delivered: 4,
};

const QUICK_PROMPTS = [
  'Implement refresh token auth with backend API, database migration, frontend UI, and QA tests',
  'Deploy payment auth service to production and rotate JWT secret keys',
  'Audit frontend accessibility, responsive layout, and XSS markdown rendering',
];

function modeLabel(mode?: OrchestrationMode): string {
  if (mode === 'system1_direct') return 'System 1 · Direct';
  if (mode === 'system2_coordinated') return 'System 2 · Coordinated';
  if (mode === 'system3_supervised') return 'System 3 · Supervised';
  return 'Auto-Classified';
}

// Older brain turns stored markdown with backslash escapes. Decode them before rendering.
function brainMarkdown(content: string): string {
  return content.replace(/\\([*_`#>-])/g, '$1');
}

function statusTone(status: string): string {
  if (
    status === 'completed' ||
    status === 'approved' ||
    status === 'completion' ||
    status === 'human_approved' ||
    status === 'verified_ready_for_human' ||
    status === 'delivered'
  ) {
    return 'ok';
  }
  if (
    status === 'blocked' ||
    status === 'awaiting_approval' ||
    status === 'waiting_approval' ||
    status === 'failed' ||
    status === 'error' ||
    status === 'critical' ||
    status === 'cancelled' ||
    status === 'rejected' ||
    status === 'changes_requested'
  ) {
    return 'danger';
  }
  if (status === 'warning' || status === 'high' || status === 'review_required' || status === 'approval' || status === 'pending') {
    return 'warn';
  }
  if (status === 'running' || status === 'active' || status === 'execution' || status === 'ready' || status === 'assigned') {
    return 'accent';
  }
  return '';
}

function laneLabel(lane: number): string {
  if (lane === 0) return 'Lane 0 · Architecture, Product & Security Gate';
  if (lane === 1) return 'Lane 1 · Parallel Implementation (Backend · DB · Frontend · DevOps · AI)';
  if (lane === 2) return 'Lane 2 · Parallel Verification (Code Review · QA)';
  return 'Lane 3 · Documentation & Release';
}

export function BrainView({
  sessions,
  initialProjectId,
  initialSessionId,
  plans,
  verticals,
  projects,
  repositories,
  agents,
  approvals,
  memoryEntries,
  modelRoutes,
  currentUser,
  onRefresh,
  onToast,
  onNavigate,
  onWorkflowBrief,
}: BrainViewProps): ReactElement {
  const { ask, question } = useAsk();
  const [selectedSessionId, setSelectedSessionId] = useState<string | null>(initialSessionId ?? null);
  const [selectedProjectId, setSelectedProjectId] = useState(initialProjectId ?? '');
  const [modeHint, setModeHint] = useState<'' | OrchestrationMode>('');
  const [createTasks, setCreateTasks] = useState(true);
  const [promptText, setPromptText] = useState('');
  const [sending, setSending] = useState(false);

  const [inspectorTab, setInspectorTab] = useState<'dag' | 'review' | 'context' | 'approvals' | 'timeline'>('dag');
  const [contextBundle, setContextBundle] = useState<ProjectContextBundle | null>(null);
  const [loadingContext, setLoadingContext] = useState(false);

  // Phase 9 Live Multi-Agent State
  const [workspaces, setWorkspaces] = useState<ExecutionWorkspace[]>([]);
  const [reviews, setReviews] = useState<ReviewReport[]>([]);
  const [schedulerCfg, setSchedulerCfg] = useState<SchedulerConfig | null>(null);
  const [activeConcurrentSteps, setActiveConcurrentSteps] = useState(0);
  const [activeDiff, setActiveDiff] = useState<{ workspaceId: string; branch: string; changedFiles: string[]; diff: string; error?: string } | null>(null);
  const [expandedContextStepId, setExpandedContextStepId] = useState<string | null>(null);

  // Evidence attachment form
  const [showEvidenceForm, setShowEvidenceForm] = useState(false);
  const [evKind, setEvKind] = useState<EvidenceKind>('test_run');
  const [evTitle, setEvTitle] = useState('');
  const [evSummary, setEvSummary] = useState('');
  const [evUrl, setEvUrl] = useState('');
  const [evStepId, setEvStepId] = useState('');

  // Artifact form
  const [showArtifactForm, setShowArtifactForm] = useState(false);
  const [artKind, setArtKind] = useState<CollaborationArtifactKind>('handoff');
  const [artTitle, setArtTitle] = useState('');
  const [artSummary, setArtSummary] = useState('');
  const [actionBusy, setActionBusy] = useState(false);

  const activeSession = sessions.find((s) => s.id === selectedSessionId) ?? sessions[0] ?? null;
  const activePlan =
    (activeSession?.activePlanId ? plans.find((p) => p.id === activeSession.activePlanId) : null) ??
    plans.find((p) => activeSession && p.sessionId === activeSession.id) ??
    plans[0] ??
    null;

  const effectiveProjectId = selectedProjectId || activeSession?.projectId || activePlan?.projectId || '';
  const linkedApproval = activePlan?.securityPolicyGate.approvalId
    ? approvals.find((a) => a.id === activePlan.securityPolicyGate.approvalId) ?? null
    : null;

  const loadContext = useCallback(async (projectId?: string) => {
    setLoadingContext(true);
    try {
      const { context } = await api.getBrainContext(projectId || undefined);
      setContextBundle(context);
    } catch {
      setContextBundle(null);
    } finally {
      setLoadingContext(false);
    }
  }, []);

  const loadPlanRuntime = useCallback(async (planId?: string) => {
    try {
      const sched = await api.getSchedulerStatus();
      setSchedulerCfg(sched.config);
      setActiveConcurrentSteps(sched.activeConcurrentSteps);
    } catch {
      // ignore scheduler fetch failure
    }
    if (!planId) {
      setWorkspaces([]);
      setReviews([]);
      return;
    }
    try {
      const [wsRes, revRes] = await Promise.all([api.getPlanWorkspaces(planId), api.getPlanReviews(planId)]);
      setWorkspaces(wsRes.workspaces);
      setReviews(revRes.reviews);
    } catch {
      setWorkspaces([]);
      setReviews([]);
    }
  }, []);

  useEffect(() => {
    void loadContext(effectiveProjectId || undefined);
  }, [effectiveProjectId, loadContext, projects.length, memoryEntries.length]);

  useEffect(() => {
    setActiveDiff(null);
    void loadPlanRuntime(activePlan?.id);
  }, [activePlan?.id, activePlan?.updatedAt, loadPlanRuntime]);

  const verticalLabel = (id: string): string => {
    const v = verticals.find((item) => item.id === id);
    return v ? `${v.code} ${v.name}` : id;
  };

  const agentName = (id?: string): string => {
    if (!id) return 'Unassigned';
    const a = agents.find((item) => item.id === id);
    return a ? `${a.name} (${a.provider})` : id;
  };

  async function handleNewSession(): Promise<void> {
    try {
      const { session } = await api.createBrainSession({
        projectId: selectedProjectId || undefined,
      });
      setSelectedSessionId(session.id);
      await onRefresh();
      onToast('Started new Brain session');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create Brain session');
    }
  }

  async function handleDeleteSession(id: string): Promise<void> {
    try {
      await api.deleteBrainSession(id);
      if (selectedSessionId === id) setSelectedSessionId(null);
      await onRefresh();
      onToast('Brain session removed');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete session');
    }
  }

  async function handleSendPrompt(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!promptText.trim()) return;
    setSending(true);
    try {
      let targetSessionId = activeSession?.id;
      if (!targetSessionId) {
        const created = await api.createBrainSession({
          projectId: selectedProjectId || undefined,
        });
        targetSessionId = created.session.id;
        setSelectedSessionId(targetSessionId);
      }

      const result = await api.sendBrainMessage(targetSessionId, {
        content: promptText.trim(),
        projectId: selectedProjectId || undefined,
        modeHint: modeHint || undefined,
        createTasks,
      });

      setPromptText('');
      if (result.plan.projectId && !selectedProjectId) {
        setSelectedProjectId(result.plan.projectId);
      }
      setInspectorTab(result.approval ? 'approvals' : 'dag');
      await onRefresh();
      await loadContext(result.plan.projectId || selectedProjectId || undefined);
      await loadPlanRuntime(result.plan.id);

      if (result.approval) {
        onToast(`System 3 Security Gate triggered: approval ${result.approval.id} created`);
      } else {
        onToast(`Parallel DAG plan ${result.plan.id} created (${result.plan.steps.length} steps)`);
      }
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Brain orchestration request failed');
    } finally {
      setSending(false);
    }
  }

  async function handleDecideApproval(approval: Approval, decision: 'approved' | 'rejected'): Promise<void> {
    setActionBusy(true);
    try {
      await api.decideApproval(approval.id, {
        decision,
        note: `${decision === 'approved' ? 'Approved' : 'Rejected'} in Central Brain by ${currentUser.name}`,
      });
      await onRefresh();
      onToast(`Approval ${approval.id} marked ${decision}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Approval decision failed');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleScheduleReady(plan: OrchestrationPlan): Promise<void> {
    setActionBusy(true);
    try {
      const res = await api.scheduleBrainPlan(plan.id);
      await onRefresh();
      await loadPlanRuntime(plan.id);
      onToast(
        res.scheduledCount > 0
          ? `Scheduled ${res.scheduledCount} ready step(s) across isolated workspace(s)`
          : res.skipped[0]?.reason || 'No ready steps available to schedule',
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Scheduling blocked');
    } finally {
      setActionBusy(false);
    }
  }

  async function handlePauseResume(plan: OrchestrationPlan): Promise<void> {
    setActionBusy(true);
    try {
      if (plan.paused) {
        await api.resumeBrainPlan(plan.id);
        onToast(`Resumed plan ${plan.id}`);
      } else {
        await api.pauseBrainPlan(plan.id);
        onToast(`Paused plan ${plan.id}`);
      }
      await onRefresh();
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Pause/Resume failed');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleCancelPlan(plan: OrchestrationPlan): Promise<void> {
    setActionBusy(true);
    try {
      await api.cancelBrainPlan(plan.id);
      await onRefresh();
      onToast(`Cancelled plan ${plan.id}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Cancel failed');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleRetryStep(plan: OrchestrationPlan, stepId: string): Promise<void> {
    setActionBusy(true);
    try {
      await api.retryPlanStep(plan.id, stepId);
      await onRefresh();
      onToast(`Step ${stepId} queued for retry`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Retry failed');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleInspectDiff(ws: ExecutionWorkspace): Promise<void> {
    setActionBusy(true);
    try {
      const res = await api.getWorkspaceDiff(ws.id);
      setActiveDiff({
        workspaceId: ws.id,
        branch: ws.branchName,
        changedFiles: res.changedFiles,
        diff: res.diff,
        error: res.error,
      });
      await loadPlanRuntime(ws.planId);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to inspect workspace diff');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleCleanupWorkspace(ws: ExecutionWorkspace): Promise<void> {
    setActionBusy(true);
    try {
      await api.cleanupWorkspace(ws.id);
      if (activeDiff?.workspaceId === ws.id) setActiveDiff(null);
      await loadPlanRuntime(ws.planId);
      onToast(`Cleaned isolated workspace ${ws.branchName}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Workspace cleanup failed');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleRunReview(plan: OrchestrationPlan): Promise<void> {
    setActionBusy(true);
    try {
      const { review } = await api.runPlanReview(plan.id);
      await onRefresh();
      await loadPlanRuntime(plan.id);
      setInspectorTab('review');
      onToast(`Automated review complete (${review.status}) · ${review.conflicts.length} conflict(s), ${review.findings.length} finding(s)`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Automated review failed');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleDecideReview(reviewId: string, decision: 'approve' | 'reject',
    githubHead?: ReviewReport['approvedGitHubHead']): Promise<void> {
    setActionBusy(true);
    try {
      await api.decideReview(reviewId, { decision, note: `${decision} by ${currentUser.name}`, githubHead });
      await onRefresh();
      if (activePlan) await loadPlanRuntime(activePlan.id);
      onToast(`Review ${reviewId} marked ${decision === 'approve' ? 'human_approved' : 'rejected'}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Review decision failed');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleDeliverPlan(plan: OrchestrationPlan, head?: ReviewReport['approvedGitHubHead']): Promise<void> {
    setActionBusy(true);
    try {
      const res = await api.deliverBrainPlan(plan.id, head ? {
        createPullRequest: true, repositoryId: head.repositoryId, headBranch: head.branch,
      } : undefined);
      await onRefresh();
      await loadPlanRuntime(plan.id);
      onToast(res.prUrl ? `Delivered plan ${plan.id} with PR ${res.prUrl}` : `Plan ${plan.id} marked DELIVERED with verified evidence`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Delivery blocked by evidence/approval gate');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleCreateArtifact(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!activePlan) return;
    setActionBusy(true);
    try {
      await api.createPlanArtifact(activePlan.id, {
        kind: artKind,
        title: artTitle,
        summary: artSummary,
      });
      setArtTitle('');
      setArtSummary('');
      setShowArtifactForm(false);
      await onRefresh();
      onToast('Collaboration artifact recorded');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create artifact');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleAttachEvidence(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!activePlan) return;
    setActionBusy(true);
    try {
      await api.attachPlanEvidence(activePlan.id, {
        kind: evKind,
        title: evTitle,
        summary: evSummary,
        url: evUrl || undefined,
        stepId: evStepId || undefined,
      });
      setEvTitle('');
      setEvSummary('');
      setEvUrl('');
      setEvStepId('');
      setShowEvidenceForm(false);
      await onRefresh();
      onToast('Verifiable evidence attached to plan');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to attach evidence');
    } finally {
      setActionBusy(false);
    }
  }

  async function handleCompletePlan(plan: OrchestrationPlan): Promise<void> {
    setActionBusy(true);
    try {
      const res = await api.completeBrainPlan(plan.id);
      await onRefresh();
      onToast(`Plan ${plan.id} completed and recorded in Central Brain Memory (${res.memoryEntry.id})`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Completion blocked by verification gate');
    } finally {
      setActionBusy(false);
    }
  }

  const configuredRoutesCount = modelRoutes.filter((r) => r.enabled && r.configured).length;
  const totalAgentCost = agents.reduce((sum, a) => sum + a.totalCostUsd, 0);
  const totalRouteTokens = modelRoutes.reduce((sum, r) => sum + r.totalTokens, 0);
  const latestBrainEvents =
    [...(activeSession?.messages ?? [])].reverse().find((m) => m.role === 'brain' && m.events && m.events.length > 0)?.events ?? [];
  const canDecideApprovals = ['owner', 'admin', 'tech_lead', 'devops', 'reviewer'].includes(currentUser.role);

  // Group active plan steps into parallel execution lanes
  const stepsByLane = new Map<number, OrchestrationStep[]>();
  for (const step of activePlan?.steps ?? []) {
    const lane = step.lane ?? 0;
    const list = stepsByLane.get(lane) ?? [];
    list.push(step);
    stepsByLane.set(lane, list);
  }
  const laneKeys = [...stepsByLane.keys()].sort((a, b) => a - b);
  const currentDeliveryRank = DELIVERY_ORDER[activePlan?.deliveryState ?? 'in_progress'] ?? 0;

  return (
    <div className="kp-view-page">
      <header className="kp-view-header kp-plans-head">
        <div>
          <p className="kp-view-subtitle">Plans of the project, step by step, with their reviews.</p>
        </div>
        <div className="kp-view-actions">
          <div className="cc-brain-selector-group">
            <label className="cc-label" htmlFor="brain-project-select" style={{ margin: 0 }}>Project</label>
            <select
              id="brain-project-select"
              className="cc-select cc-brain-select"
              value={selectedProjectId}
              onChange={(e) => setSelectedProjectId(e.target.value)}
            >
              <option value="">Auto-detect from request</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.key}: {p.name} ({p.environment})
                </option>
              ))}
            </select>
          </div>
          <div className="cc-brain-selector-group">
            <label className="cc-label" htmlFor="brain-session-select" style={{ margin: 0 }}>Session</label>
            <select
              id="brain-session-select"
              className="cc-select cc-brain-select"
              value={activeSession?.id ?? ''}
              onChange={(e) => setSelectedSessionId(e.target.value || null)}
            >
              {sessions.length === 0 && <option value="">New Session (auto-created on send)</option>}
              {sessions.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.title} ({s.messages.length} msgs)
                </option>
              ))}
            </select>
          </div>
          <button type="button" className="cc-btn cc-btn-sm" onClick={() => void handleNewSession()}>
            <Plus size={13} aria-hidden="true" /> New Session
          </button>
          {activeSession && (
            <button
              type="button"
              className="cc-btn cc-btn-sm cc-btn-ghost"
              onClick={() => ask(removal('Delete', activeSession.title, 'The conversation and the plans made in it are deleted.'), () => void handleDeleteSession(activeSession.id))}
              title="Delete active session"
              aria-label="Delete active session"
            >
              <Trash2 size={13} aria-hidden="true" />
            </button>
          )}
        </div>
      </header>

      <SideSheet
        open={showEvidenceForm && Boolean(activePlan)}
        title="Attach Verifiable Evidence"
        subtitle="Record test output, commit proof, or audit links to unlock dependent steps."
        onClose={() => setShowEvidenceForm(false)}
      >
        {activePlan && (
          <form onSubmit={handleAttachEvidence} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div className="cc-grid-2">
              <label className="cc-field">
                <span className="cc-label">Evidence Kind</span>
                <select className="cc-select" value={evKind} onChange={(e) => setEvKind(e.target.value as EvidenceKind)}>
                  <option value="test_run">Automated Test Run</option>
                  <option value="pr">Pull Request</option>
                  <option value="commit">Git Commit</option>
                  <option value="ci_workflow">CI/CD Workflow</option>
                  <option value="security_scan">Security Scan</option>
                  <option value="audit_log">Audit Log Proof</option>
                  <option value="manual_verification">Manual Verification</option>
                </select>
              </label>
              <label className="cc-field">
                <span className="cc-label">Target Step (optional)</span>
                <select className="cc-select" value={evStepId} onChange={(e) => setEvStepId(e.target.value)}>
                  <option value="">Plan-level evidence</option>
                  {activePlan.steps.map((st) => (
                    <option key={st.id} value={st.id}>L{st.lane ?? 0} #{st.order} {verticalLabel(st.verticalId)}</option>
                  ))}
                </select>
              </label>
            </div>
            <label className="cc-field">
              <span className="cc-label">Title</span>
              <input
                className="cc-input"
                placeholder="Vitest suite passed"
                value={evTitle}
                onChange={(e) => setEvTitle(e.target.value)}
                required
              />
            </label>
            <label className="cc-field">
              <span className="cc-label">Verifiable Summary / Output</span>
              <textarea
                className="cc-textarea"
                style={{ minHeight: 72 }}
                placeholder="All unit and integration tests exited 0 with zero regressions"
                value={evSummary}
                onChange={(e) => setEvSummary(e.target.value)}
                required
              />
            </label>
            <label className="cc-field">
              <span className="cc-label">Reference URL (optional)</span>
              <input className="cc-input" placeholder="https://github.com/..." value={evUrl} onChange={(e) => setEvUrl(e.target.value)} />
            </label>
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={actionBusy}>Save Evidence</button>
              <button type="button" className="cc-btn" onClick={() => setShowEvidenceForm(false)}>Cancel</button>
            </div>
          </form>
        )}
      </SideSheet>

      <SideSheet
        open={showArtifactForm && Boolean(activePlan)}
        title="Record Artifact / Handoff"
        subtitle="Capture a structured collaboration handoff, finding, or completion report."
        onClose={() => setShowArtifactForm(false)}
      >
        {activePlan && (
          <form onSubmit={handleCreateArtifact} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <label className="cc-field">
              <span className="cc-label">Kind</span>
              <select className="cc-select" value={artKind} onChange={(e) => setArtKind(e.target.value as CollaborationArtifactKind)}>
                <option value="handoff">Handoff</option>
                <option value="finding">Finding</option>
                <option value="architecture_decision">Architecture Decision</option>
                <option value="code_change">Code Change</option>
                <option value="review_comment">Review Comment</option>
                <option value="completion_report">Completion Report</option>
              </select>
            </label>
            <label className="cc-field">
              <span className="cc-label">Title</span>
              <input className="cc-input" value={artTitle} onChange={(e) => setArtTitle(e.target.value)} required placeholder="Backend API contract ready for Frontend" />
            </label>
            <label className="cc-field">
              <span className="cc-label">Summary</span>
              <textarea className="cc-textarea" style={{ minHeight: 80 }} value={artSummary} onChange={(e) => setArtSummary(e.target.value)} required />
            </label>
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={actionBusy}>Save Artifact</button>
              <button type="button" className="cc-btn" onClick={() => setShowArtifactForm(false)}>Cancel</button>
            </div>
          </form>
        )}
      </SideSheet>

      {/* Structured Workflow Stage & Scheduler Telemetry Strip */}
      <div className="cc-panel">
        <div className="cc-brain-stage-strip">
          <div className="cc-brain-stages">
            {WORKFLOW_STAGES.map((st, idx) => {
              const isCurrent = activePlan?.stage === st.id;
              const isDone = activePlan?.stage === 'completion';
              return (
                <span key={st.id} className={`cc-brain-stage-item ${isCurrent ? 'active' : isDone ? 'done' : ''}`}>
                  <span className="cc-mono" style={{ fontSize: 11 }}>{idx + 1}.</span> {st.label}
                </span>
              );
            })}
          </div>
          <div className="cc-brain-telemetry-meta">
            <span>
              Scheduler: <strong className="cc-num">{activeConcurrentSteps}/{schedulerCfg?.maxConcurrentAgents ?? 3}</strong> slots
            </span>
            <span>·</span>
            <span>Verticals: <strong className="cc-num">{verticals.filter((v) => v.status === 'active').length}</strong></span>
            <span>·</span>
            <span>Memory: <strong className="cc-num">{memoryEntries.filter((m) => m.status !== 'invalidated').length}</strong></span>
            <span>·</span>
            <span className="cc-mono">
              {contextBundle?.intelligenceSummary
                ? `Index: ${contextBundle.intelligenceSummary.totalFilesIndexed} files`
                : 'Index: Not indexed'}
            </span>
            <span>·</span>
            <span className="cc-mono">
              Cost: {totalAgentCost > 0 || totalRouteTokens > 0 ? `$${totalAgentCost.toFixed(2)}` : 'Unavailable'}
            </span>
          </div>
        </div>
      </div>

      {/* Main Split Console: Persistent Brain Conversation (Left) + Multi-Agent Orchestration Inspector (Right) */}
      <div className="cc-brain-grid">
        {/* Left: Conversation Thread & Command Composer */}
        <div className="cc-panel cc-brain-thread-panel">
          <div className="cc-panel-head">
            <div>
              <h2 className="cc-panel-title">
                {activeSession ? activeSession.title : 'Kepler Central Engineering Brain'}
              </h2>
              <span className="cc-panel-sub">
                {activePlan
                  ? `${modeLabel(activePlan.mode)} · Risk: ${activePlan.riskLevel.toUpperCase()} · Plan ${activePlan.id}${activePlan.paused ? ' · PAUSED' : ''}`
                  : 'Single engineering entry point that reads the code map, decomposes parallel DAGs, isolates workspaces, and enforces verification'}
              </span>
            </div>
            {activePlan && <StepStateBadge status={activePlan.stage} />}
          </div>

          <div className="cc-brain-messages">
            {(!activeSession || activeSession.messages.length === 0) ? (
              <div className="cc-brain-empty">
                <div style={{ fontSize: 15, fontWeight: 600, color: 'var(--cc-text)', marginBottom: 6 }}>
                  Central Brain & Multi-Agent Execution Console
                </div>
                <p style={{ margin: '0 0 14px', color: 'var(--cc-text-2)', maxWidth: 560 }}>
                  Ask architectural questions against indexed repositories or launch multi-vertical engineering plans. The Brain constructs parallel
                  execution lanes, builds scoped Context Packages, isolates workspaces, runs automated review checks, and enforces human approval gates.
                </p>
                <div className="cc-brain-prompts">
                  {QUICK_PROMPTS.map((q) => (
                    <button
                      key={q}
                      type="button"
                      className="cc-brain-prompt-btn"
                      onClick={() => setPromptText(q)}
                    >
                      {q}
                    </button>
                  ))}
                </div>
              </div>
            ) : (
              activeSession.messages.map((msg) => (
                <div key={msg.id} className={`cc-brain-msg ${msg.role}`}>
                  <div className="cc-brain-msg-head">
                    <span style={{ fontWeight: 600 }}>{msg.authorName}</span>
                    <span className="cc-row-meta cc-mono">{new Date(msg.createdAt).toLocaleTimeString()}</span>
                  </div>
                  {msg.role === 'brain' && msg.involvedVerticalIds && msg.involvedVerticalIds.length > 0 && (
                    <div className="cc-brain-msg-meta">
                      <span>{modeLabel(msg.mode)}</span>
                      <span>·</span>
                      <span>{msg.involvedVerticalIds.map(verticalLabel).join(' · ')}</span>
                    </div>
                  )}
                  <div className="cc-brain-msg-body">
                    {msg.role !== 'user' ? (
                      <MarkdownView markdown={brainMarkdown(msg.content)} />
                    ) : (
                      msg.content
                    )}
                  </div>
                  {msg.events && msg.events.length > 0 && (
                    <details className="cc-brain-events-disclosure">
                      <summary>Structured 12-Step Orchestration Workflow ({msg.events.length} stages)</summary>
                      <div className="cc-brain-mini-timeline">
                        {msg.events.slice(0, 8).map((ev) => (
                          <div key={ev.id} className="cc-brain-mini-ev">
                            <span className={`cc-status ${statusTone(ev.status)}`}>
                              <span className="cc-status-dot" />
                              {ev.title}
                            </span>
                            <span className="cc-row-meta">{ev.detail}</span>
                          </div>
                        ))}
                      </div>
                    </details>
                  )}
                </div>
              ))
            )}
          </div>

          <form className="cc-brain-composer" onSubmit={handleSendPrompt}>
            <textarea
              className="cc-textarea"
              aria-label="Message to the Central Brain"
              style={{ minHeight: 74 }}
              placeholder="Ask the Central Brain to analyze architecture, plan parallel multi-agent work, audit security, or deploy..."
              value={promptText}
              onChange={(e) => setPromptText(e.target.value)}
              disabled={sending}
              required
            />
            <div className="cc-brain-composer-bar">
              <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
                <select
                  className="cc-select"
                  style={{ width: 210, padding: '4px 8px', fontSize: 12 }}
                  value={modeHint}
                  onChange={(e) => setModeHint(e.target.value as '' | OrchestrationMode)}
                  aria-label="Orchestration Mode"
                >
                  <option value="">Mode: Auto-classify (System 1/2/3)</option>
                  <option value="system2_coordinated">Force System 2 · Coordinated</option>
                  <option value="system3_supervised">Force System 3 · Supervised</option>
                </select>
                <label style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: 12, color: 'var(--cc-text-2)', cursor: 'pointer' }}>
                  <input type="checkbox" checked={createTasks} onChange={(e) => setCreateTasks(e.target.checked)} />
                  Create delegated tasks
                </label>
              </div>
              <button
                type="button"
                className="cc-btn cc-btn-outline"
                disabled={sending || !effectiveProjectId || !promptText.trim() || promptText.trim().length > 1500}
                onClick={() => onWorkflowBrief(effectiveProjectId, promptText.trim())}
              >
                Draft workflow
              </button>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={sending || !promptText.trim()}>
                <Send size={13} /> {sending ? 'Orchestrating...' : 'Send to Brain'}
              </button>
            </div>
          </form>
        </div>

        {/* Right: Live Multi-Agent Orchestration Inspector */}
        <div className="cc-panel cc-brain-inspector">
          <div className="cc-panel-head" style={{ flexWrap: 'wrap' }}>
            <div className="cc-tabs">
              <button type="button" className={`cc-tab ${inspectorTab === 'dag' ? 'active' : ''}`} onClick={() => setInspectorTab('dag')}>
                Execution DAG
              </button>
              <button type="button" className={`cc-tab ${inspectorTab === 'review' ? 'active' : ''}`} onClick={() => setInspectorTab('review')}>
                Workspaces & Review
              </button>
              <button type="button" className={`cc-tab ${inspectorTab === 'context' ? 'active' : ''}`} onClick={() => setInspectorTab('context')}>
                Context
              </button>
              <button type="button" className={`cc-tab ${inspectorTab === 'approvals' ? 'active' : ''}`} onClick={() => setInspectorTab('approvals')}>
                Evidence ({activePlan?.evidence.length ?? 0})
              </button>
              <button type="button" className={`cc-tab ${inspectorTab === 'timeline' ? 'active' : ''}`} onClick={() => setInspectorTab('timeline')}>
                Timeline
              </button>
            </div>
          </div>

          <div className="cc-panel-body cc-brain-inspector-body">
            {/* TAB 1: PARALLEL EXECUTION DAG & CONTROLS */}
            {inspectorTab === 'dag' && (
              activePlan ? (
                <div>
                  {/* 4-Stage Delivery Lifecycle Bar */}
                  <div className="cc-delivery-strip" aria-label="Delivery lifecycle status">
                    <span style={{ fontWeight: 600, color: 'var(--cc-text-2)', marginRight: 4 }}>Delivery Gate:</span>
                    {DELIVERY_STAGES.map((ds, i) => {
                      const reached = currentDeliveryRank >= i + 1;
                      return (
                        <span key={ds.id} className={`cc-delivery-step ${reached ? 'reached' : ''}`}>
                          {ds.label}
                        </span>
                      );
                    })}
                  </div>

                  {activePlan.securityPolicyGate.required && (
                    <div className={`cc-alert ${linkedApproval?.status === 'approved' ? 'ok' : 'error'}`}>
                      <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontWeight: 600, marginBottom: 4 }}>
                        {linkedApproval?.status === 'approved' ? <ShieldCheck size={14} aria-hidden="true" /> : <ShieldAlert size={14} aria-hidden="true" />}
                        V04 Security Policy Gate: {linkedApproval?.status === 'approved' ? 'Human Approval Granted' : 'Execution Blocked Pending Human Approval'}
                      </div>
                      <div>{activePlan.securityPolicyGate.reason}</div>
                      {linkedApproval && linkedApproval.status === 'pending' && canDecideApprovals && (
                        <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm cc-btn-ok"
                            disabled={actionBusy}
                            onClick={() => void handleDecideApproval(linkedApproval, 'approved')}
                          >
                            Approve Plan ({linkedApproval.id})
                          </button>
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm cc-btn-danger"
                            disabled={actionBusy}
                            onClick={() => void handleDecideApproval(linkedApproval, 'rejected')}
                          >
                            Reject
                          </button>
                        </div>
                      )}
                    </div>
                  )}

                  {/* Full Multi-Agent Control Bar */}
                  <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', marginBottom: 12 }}>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm cc-btn-primary"
                      disabled={actionBusy || activePlan.deliveryState === 'delivered'}
                      onClick={() => void handleScheduleReady(activePlan)}
                    >
                      <Play size={12} /> Schedule Ready Steps
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={actionBusy || activePlan.deliveryState === 'delivered'}
                      onClick={() => void handlePauseResume(activePlan)}
                    >
                      <Pause size={12} /> {activePlan.paused ? 'Resume' : 'Pause'}
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={actionBusy}
                      onClick={() => void handleRunReview(activePlan)}
                    >
                      <FileDiff size={12} /> Run Review
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={actionBusy || activePlan.deliveryState === 'delivered'}
                      onClick={() => setShowEvidenceForm(true)}
                    >
                      <ClipboardCheck size={12} aria-hidden="true" /> Attach Evidence
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm cc-btn-ok"
                      disabled={actionBusy || activePlan.stage === 'completion'}
                      onClick={() => void handleCompletePlan(activePlan)}
                    >
                      <CheckCircle2 size={12} aria-hidden="true" /> Complete
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm cc-btn-danger"
                      disabled={actionBusy || activePlan.deliveryState === 'delivered'}
                      onClick={() => void handleCancelPlan(activePlan)}
                      title="Cancel active execution steps"
                    >
                      <Square size={11} aria-hidden="true" /> Cancel
                    </button>
                  </div>

                  {/* Parallel Execution Lanes DAG */}
                  <div className="cc-dag-lanes">
                    {laneKeys.map((lane) => {
                      const laneSteps = stepsByLane.get(lane) ?? [];
                      return (
                        <div key={lane} className="cc-dag-lane">
                          <div className="cc-dag-lane-head">
                            <span>{laneLabel(lane)}</span>
                            <span className="cc-mono">{laneSteps.length} parallel step(s)</span>
                          </div>
                          <div className="cc-dag-lane-grid">
                            {laneSteps.map((step) => {
                              const ws = workspaces.find((w) => w.id === step.workspaceId);
                              const showCtx = expandedContextStepId === step.id;
                              return (
                                <div key={step.id} className="cc-brain-step-card">
                                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 6 }}>
                                    <span style={{ fontWeight: 600, fontSize: 12 }}>{verticalLabel(step.verticalId)}</span>
                                    <StepStateBadge status={step.status} />
                                  </div>
                                  <div style={{ fontSize: 12, marginTop: 4 }}>{step.title}</div>
                                  <div className="cc-row-meta" style={{ marginTop: 4 }}>
                                    Agent: {agentName(step.assignedAgentId)}
                                    {step.route ? ` · ${step.route.agent}: ${step.route.note}` : ''}
                                    {step.dependsOnStepIds.length > 0 ? ` · Waits for ${step.dependsOnStepIds.length} prereq(s)` : ' · Entry lane'}
                                  </div>
                                  {ws && (
                                    <div className="cc-row-meta cc-mono" style={{ marginTop: 3 }}>
                                      <GitBranch size={11} style={{ marginRight: 4, verticalAlign: 'middle' }} />
                                      {ws.branchName} ({ws.mode})
                                    </div>
                                  )}
                                  {step.outputSummary && (
                                    <div className="cc-row-meta" style={{ marginTop: 3, color: 'var(--cc-text-2)' }}>
                                      {step.outputSummary}
                                    </div>
                                  )}
                                  <div style={{ display: 'flex', gap: 6, marginTop: 6, flexWrap: 'wrap' }}>
                                    {step.contextPackage && (
                                      <button
                                        type="button"
                                        className="cc-btn cc-btn-sm cc-btn-ghost"
                                        onClick={() => setExpandedContextStepId(showCtx ? null : step.id)}
                                      >
                                        {showCtx ? 'Hide Context Pkg' : 'Context Pkg'}
                                      </button>
                                    )}
                                    {(step.status === 'failed' || step.status === 'cancelled') && (
                                      <button
                                        type="button"
                                        className="cc-btn cc-btn-sm"
                                        disabled={actionBusy}
                                        onClick={() => void handleRetryStep(activePlan, step.id)}
                                      >
                                        <RotateCcw size={11} /> Retry
                                      </button>
                                    )}
                                  </div>
                                  {showCtx && step.contextPackage && (
                                    <div style={{ marginTop: 8, paddingTop: 8, borderTop: '1px solid var(--cc-border)', fontSize: 11 }}>
                                      <div className="cc-mono" style={{ color: 'var(--cc-text-2)' }}>
                                        Commit: {step.contextPackage.indexedCommitSha ?? 'unindexed'}
                                      </div>
                                      <div className="cc-row-meta">
                                        Arch Nodes: {step.contextPackage.relevantArchitectureNodes.join(', ') || 'None'}
                                      </div>
                                      <div className="cc-row-meta cc-mono">
                                        Scoped Files ({step.contextPackage.relevantFiles.length}): {step.contextPackage.relevantFiles.slice(0, 5).join(', ') || 'None'}
                                      </div>
                                      <div className="cc-row-meta">
                                        Expected Output: {step.contextPackage.expectedOutput}
                                      </div>
                                    </div>
                                  )}
                                </div>
                              );
                            })}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>
              ) : (
                <EmptyStateCard
                  title="No active orchestration plan"
                  description="Send a request to the Central Brain to decompose a parallel multi-agent DAG with isolated workspaces and review gates."
                />
              )
            )}

            {/* TAB 2: ISOLATED WORKSPACES, REAL DIFF, AUTOMATED REVIEW & DELIVERY */}
            {inspectorTab === 'review' && (
              activePlan ? (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                  {/* Review & Delivery Actions */}
                  <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                    <button type="button" className="cc-btn cc-btn-sm cc-btn-primary" disabled={actionBusy} onClick={() => void handleRunReview(activePlan)}>
                      <FileDiff size={12} aria-hidden="true" /> Run Automated Review (V09/V04/V07)
                    </button>
                    {canDecideApprovals && (
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm cc-btn-ok"
                        disabled={actionBusy || activePlan.deliveryState === 'delivered'}
                        onClick={() => void handleDeliverPlan(activePlan)}
                      >
                        <Rocket size={12} aria-hidden="true" /> Deliver Plan
                      </button>
                    )}
                    <button type="button" className="cc-btn cc-btn-sm" onClick={() => setShowArtifactForm(true)}>
                      <Plus size={12} aria-hidden="true" /> Record Artifact / Handoff
                    </button>
                  </div>

                  {/* Isolated Workspaces */}
                  <div>
                    <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6, display: 'flex', alignItems: 'center', gap: 6 }}>
                      <FolderGit2 size={13} />
                      <span>Isolated Workspaces ({workspaces.length})</span>
                    </div>
                    {workspaces.length === 0 ? (
                      <div className="cc-row-meta">Click "Schedule Ready Steps" in Execution DAG to provision isolated Git worktree / sandbox workspaces.</div>
                    ) : (
                      workspaces.map((ws) => (
                        <div key={ws.id} className="cc-brain-step-card" style={{ marginBottom: 8 }}>
                          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 6 }}>
                            <span className="cc-mono" style={{ fontWeight: 600, fontSize: 11 }}>{ws.branchName}</span>
                            <span className={`cc-status ${statusTone(ws.status)}`}>{ws.status}</span>
                          </div>
                          <div className="cc-row-meta">
                            Mode: {ws.mode} · Changed files: {ws.changedFiles.length}
                            {ws.baseCommitSha ? ` · Base: ${ws.baseCommitSha.slice(0, 10)}` : ''}
                          </div>
                          {ws.error && <div className="cc-row-meta" style={{ color: 'var(--cc-warn)' }}>{ws.error}</div>}
                          <div style={{ display: 'flex', gap: 6, marginTop: 6 }}>
                            <button type="button" className="cc-btn cc-btn-sm" disabled={actionBusy} onClick={() => void handleInspectDiff(ws)}>
                              <FileDiff size={11} /> View Diff
                            </button>
                            {ws.status !== 'cleaned' && (
                              <button type="button" className="cc-btn cc-btn-sm cc-btn-ghost" disabled={actionBusy} onClick={() => ask(removal('Delete', `the workspace ${ws.branchName}`, `The branch ${ws.branchName} and its folder are deleted, with all the work in them that was not merged.`), () => void handleCleanupWorkspace(ws))}>
                                Cleanup
                              </button>
                            )}
                          </div>
                        </div>
                      ))
                    )}

                    {activeDiff && (
                      <div className="cc-brain-step-card" style={{ marginTop: 8 }}>
                        <div style={{ fontWeight: 600, fontSize: 12 }}>
                          Workspace Diff: <span className="cc-mono">{activeDiff.branch}</span> ({activeDiff.changedFiles.length} changed file(s))
                        </div>
                        {activeDiff.error && <div className="cc-row-meta" style={{ color: 'var(--cc-warn)' }}>{activeDiff.error}</div>}
                        <pre className="cc-diff-box">{activeDiff.diff || 'Working tree clean (no uncommitted diff yet).'}</pre>
                      </div>
                    )}
                  </div>

                  {/* Review Reports */}
                  <div>
                    <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>Automated Review Reports ({reviews.length})</div>
                    {reviews.length === 0 ? (
                      <div className="cc-row-meta">No review run yet. Run Automated Review to inspect diffs, detect parallel conflicts, and prepare human sign-off.</div>
                    ) : (
                      reviews.map((rev) => (
                        <div key={rev.id} className="cc-brain-step-card" style={{ marginBottom: 8 }}>
                          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 6 }}>
                            <span className="cc-mono" style={{ fontWeight: 600, fontSize: 11 }}>{rev.id}</span>
                            <span className={`cc-status ${statusTone(rev.status)}`}>{rev.status.replace(/_/g, ' ')}</span>
                          </div>
                          <div className="cc-row-meta" style={{ marginTop: 3 }}>
                            Checked files: {rev.checkedFiles.length} · Conflicts: {rev.conflicts.length} · Self-approval strictly blocked
                          </div>
                          {rev.findings.map((f) => (
                            <div key={f.id} className="cc-row-meta" style={{ marginTop: 3, color: f.severity === 'error' ? 'var(--cc-danger)' : f.severity === 'warning' ? 'var(--cc-warn)' : 'var(--cc-text-2)' }}>
                              [{f.severity.toUpperCase()} · {f.category}] {f.summary}
                            </div>
                          ))}
                          {canDecideApprovals && (rev.status === 'verified_ready_for_human' || rev.status === 'pending_review') && (
                            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
                              <button type="button" className="cc-btn cc-btn-sm cc-btn-ok" disabled={actionBusy} onClick={() => void handleDecideReview(rev.id, 'approve')}>
                                Approve Review (Human)
                              </button>
                              <button type="button" className="cc-btn cc-btn-sm cc-btn-danger" disabled={actionBusy} onClick={() => void handleDecideReview(rev.id, 'reject')}>
                                Reject
                              </button>
                            </div>
                          )}
                          {canDecideApprovals && !rev.conflicts.length && activePlan.deliveryState !== 'delivered' && (
                            <details>
                              <summary>Prepare GitHub delivery</summary>
                              <form className="vdo-workspace-actions" onSubmit={(event) => {
                                event.preventDefault();
                                const fields = new FormData(event.currentTarget);
                                void handleDecideReview(rev.id, 'approve', {
                                  repositoryId: String(fields.get('repositoryId') ?? ''),
                                  branch: String(fields.get('branch') ?? ''),
                                  sha: String(fields.get('sha') ?? ''),
                                });
                              }}>
                                <label>Repository<select name="repositoryId" className="cc-input" required
                                  defaultValue={rev.approvedGitHubHead?.repositoryId ?? ''}>
                                  <option value="">Select a repository</option>
                                  {repositories.filter((repo) => repo.projectId === rev.projectId && repo.provider === 'github')
                                    .map((repo) => <option key={repo.id} value={repo.id}>{repo.fullName}</option>)}
                                </select></label>
                                <label>Pushed branch<input name="branch" className="cc-input" required maxLength={120}
                                  defaultValue={rev.approvedGitHubHead?.branch} /></label>
                                <label>Reviewed commit SHA<input name="sha" className="cc-input" required pattern="[a-fA-F0-9]{40,64}"
                                  defaultValue={rev.approvedGitHubHead?.sha} /></label>
                                <button type="submit" className="cc-btn cc-btn-sm" disabled={actionBusy}>Approve commit</button>
                              </form>
                              {rev.status === 'human_approved' && rev.approvedGitHubHead && (
                                <button type="button" className="cc-btn cc-btn-primary" disabled={actionBusy}
                                  onClick={() => void handleDeliverPlan(activePlan, rev.approvedGitHubHead)}>Create pull request</button>
                              )}
                            </details>
                          )}
                          {rev.decidedBy && (
                            <div className="cc-row-meta cc-mono" style={{ marginTop: 4 }}>
                              Signed off by {rev.decidedBy} · {rev.decidedAt ? new Date(rev.decidedAt).toLocaleString() : ''}
                            </div>
                          )}
                        </div>
                      ))
                    )}
                  </div>

                  {/* Collaboration Artifacts */}
                  <div>
                    <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                      Structured Artifacts & Handoffs ({activePlan.artifacts?.length ?? 0})
                    </div>
                    {(!activePlan.artifacts || activePlan.artifacts.length === 0) ? (
                      <div className="cc-row-meta">No handoff artifacts recorded yet.</div>
                    ) : (
                      activePlan.artifacts.slice(0, 10).map((art) => (
                        <div key={art.id} className="cc-brain-step-card" style={{ marginBottom: 6 }}>
                          <div style={{ fontWeight: 600, fontSize: 12 }}>
                            <span className="cc-mono" style={{ color: 'var(--cc-accent)', marginRight: 6 }}>[{art.kind}]</span>
                            {art.title}
                          </div>
                          <div className="cc-row-meta" style={{ color: 'var(--cc-text-2)' }}>{art.summary}</div>
                          <div className="cc-row-meta cc-mono">{verticalLabel(art.verticalId)} · {art.createdBy}</div>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              ) : (
                <EmptyStateCard
                  title="No active orchestration plan"
                  description="Create an orchestration plan to manage workspaces, diffs, and automated reviews."
                />
              )
            )}

            {/* TAB 3: PROJECT CONTEXT & PROJECT INTELLIGENCE PROVENANCE */}
            {inspectorTab === 'context' && (
              loadingContext ? (
                <ViewSkeleton shape="list" />
              ) : contextBundle ? (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                  <div>
                    <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 4 }}>Active Project Scope</div>
                    {contextBundle.project ? (
                      <>
                        <div style={{ fontWeight: 600 }}>{contextBundle.project.key}: {contextBundle.project.name}</div>
                        <div className="cc-row-meta">
                          {contextBundle.project.environment} · {contextBundle.project.status}
                          {contextBundle.techStack.length > 0 ? ` · Stack: ${contextBundle.techStack.join(', ')}` : ''}
                        </div>
                      </>
                    ) : (
                      <div className="cc-row-meta">Workspace-wide scope (no specific project selected).</div>
                    )}
                  </div>

                  {/* Code map provenance Card */}
                  <div className="cc-brain-step-card">
                    <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 4 }}>
                      <span style={{ fontWeight: 600, fontSize: 12 }}>From the code map</span>
                      <button type="button" className="cc-btn cc-btn-sm cc-btn-ghost" onClick={() => onNavigate('projects')}>
                        Open Intelligence
                      </button>
                    </div>
                    {contextBundle.intelligenceSummary ? (
                      <>
                        <div className="cc-row-meta cc-mono">
                          {contextBundle.intelligenceSummary.totalFilesIndexed} files · {contextBundle.intelligenceSummary.totalApiEndpoints} APIs ·{' '}
                          {contextBundle.intelligenceSummary.totalDatabaseSchemas} DB schemas · {contextBundle.intelligenceSummary.totalTestSuites} test suites
                        </div>
                        <div className="cc-row-meta" style={{ marginTop: 4 }}>
                          Modules: {contextBundle.intelligenceSummary.architectureNodes.join(', ')}
                        </div>
                        {contextBundle.intelligenceSummary.provenance.map((p) => (
                          <div key={p.repositoryFullName} className="cc-row-meta cc-mono" style={{ marginTop: 2 }}>
                            {p.repositoryFullName} ({p.branch}) @ {p.commitSha} [{p.status}]
                          </div>
                        ))}
                      </>
                    ) : (
                      <div className="cc-row-meta">No repository indexed yet for this project scope.</div>
                    )}
                  </div>

                  <div>
                    <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 4 }}>
                      Connected Repositories ({contextBundle.repositories.length})
                    </div>
                    {contextBundle.repositories.length === 0 ? (
                      <div className="cc-row-meta">No repositories attached to this scope.</div>
                    ) : (
                      contextBundle.repositories.map((r) => (
                        <div key={r.id} className="cc-row-meta cc-mono" style={{ padding: '2px 0' }}>
                          {r.fullName} @ {r.defaultBranch} ({r.indexStatus ?? 'not_indexed'})
                        </div>
                      ))
                    )}
                  </div>

                  <div>
                    <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 4 }}>
                      Security Constraints ({contextBundle.securityConstraints.length})
                    </div>
                    {contextBundle.securityConstraints.map((c, idx) => (
                      <div key={idx} className="cc-row-meta" style={{ padding: '2px 0' }}>• {c}</div>
                    ))}
                  </div>
                </div>
              ) : (
                <div className="cc-empty">Unable to load project context.</div>
              )
            )}

            {/* TAB 4: APPROVALS & EVIDENCE LEDGER */}
            {inspectorTab === 'approvals' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
                <div>
                  <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>Linked Human Approval</div>
                  {linkedApproval ? (
                    <div className="cc-brain-step-card">
                      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                        <span style={{ fontWeight: 600 }}>{linkedApproval.title}</span>
                        <span className={`cc-status ${statusTone(linkedApproval.status)}`}>
                          <span className="cc-status-dot" />
                          {linkedApproval.status}
                        </span>
                      </div>
                      <div className="cc-row-meta" style={{ marginTop: 4 }}>{linkedApproval.rationale}</div>
                      {linkedApproval.status === 'pending' && canDecideApprovals && (
                        <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
                          <button type="button" className="cc-btn cc-btn-sm cc-btn-ok" disabled={actionBusy} onClick={() => void handleDecideApproval(linkedApproval, 'approved')}>
                            Approve
                          </button>
                          <button type="button" className="cc-btn cc-btn-sm cc-btn-danger" disabled={actionBusy} onClick={() => void handleDecideApproval(linkedApproval, 'rejected')}>
                            Reject
                          </button>
                        </div>
                      )}
                    </div>
                  ) : (
                    <div className="cc-row-meta">No approval gate required for the active plan.</div>
                  )}
                </div>

                <div>
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 6 }}>
                    <span style={{ fontWeight: 600, fontSize: 12 }}>Verifiable Evidence Ledger ({activePlan?.evidence.length ?? 0})</span>
                    {activePlan && activePlan.deliveryState !== 'delivered' && (
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        onClick={() => setShowEvidenceForm(true)}
                      >
                        <Plus size={12} aria-hidden="true" /> Attach Evidence
                      </button>
                    )}
                  </div>
                  {!activePlan || activePlan.evidence.length === 0 ? (
                    <div className="cc-row-meta">No verifiable evidence attached yet. Completion and delivery are strictly blocked until evidence is recorded.</div>
                  ) : (
                    activePlan.evidence.map((ev) => (
                      <div key={ev.id} className="cc-brain-step-card" style={{ marginBottom: 8 }}>
                        <div style={{ fontWeight: 600, fontSize: 12 }}>
                          <span className="cc-mono" style={{ color: 'var(--cc-accent)', marginRight: 6 }}>[{ev.kind}]</span>
                          {ev.title}
                        </div>
                        <div className="cc-row-meta" style={{ marginTop: 3, color: 'var(--cc-text-2)' }}>{ev.summary}</div>
                        <div className="cc-row-meta cc-mono" style={{ marginTop: 3 }}>
                          Verified by {ev.verifiedBy}
                          {ev.commitSha ? ` · commit:${ev.commitSha}` : ''}
                          {ev.runId ? ` · run:${ev.runId}` : ''}
                        </div>
                      </div>
                    ))
                  )}
                </div>
              </div>
            )}

            {/* TAB 5: TIMELINE & SCHEDULER TELEMETRY */}
            {inspectorTab === 'timeline' && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                <div className="cc-brain-step-card">
                  <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 4 }}>Scheduler & Model Router</div>
                  <div className="cc-row-meta cc-mono">
                    Concurrency Cap: {schedulerCfg?.maxConcurrentAgents ?? 3} · Retries: {schedulerCfg?.maxRetries ?? 2} · Configured Routes: {configuredRoutesCount}
                  </div>
                  <div className="cc-row-meta cc-mono" style={{ marginTop: 3 }}>
                    Active Route: {activePlan?.modelRouteUsed ? `${activePlan.modelRouteUsed.name} (${activePlan.modelRouteUsed.provider}/${activePlan.modelRouteUsed.modelId})` : 'None configured'}
                  </div>
                </div>

                <div>
                  <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                    12-Step Brain Activity Timeline ({latestBrainEvents.length})
                  </div>
                  {latestBrainEvents.length === 0 ? (
                    <div className="cc-row-meta">Send a request to the Brain to inspect its live 12-step orchestration workflow.</div>
                  ) : (
                    latestBrainEvents.map((ev) => (
                      <div key={ev.id} style={{ padding: '7px 0', borderBottom: '1px solid var(--cc-border)' }}>
                        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8 }}>
                          <span className={`cc-status ${statusTone(ev.status)}`}>
                            <span className="cc-status-dot" />
                            {ev.title}
                          </span>
                          <span className="cc-row-meta cc-mono">{ev.stage}</span>
                        </div>
                        <div className="cc-row-meta" style={{ marginTop: 2, color: 'var(--cc-text-2)' }}>{ev.detail}</div>
                      </div>
                    ))
                  )}
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
      {question}
    </div>
  );
}
