import { useState, type FormEvent, type ReactElement } from 'react';
import { Plus } from 'lucide-react';
import type {
  AgentRun,
  Approval,
  HerdrSession,
  Incident,
  Project,
  Repository,
  Task,
  TeamNotification,
  UserPublic,
} from '../../../../shared/commandCenter';
import { formatRelativeTime, humanStatus } from '../agentManagerHelpers';
import { StatePill, Surface, SurfaceRow } from '../components/Surface';
import { daemonLine, mandateLabel, mandateWhy } from '../mandateText';
import { api } from '../apiClient';
import { SideSheet, StepStateBadge } from '../components/UiStates';
import type { MissionRuntimeBridge } from '../missionRuntimeTypes';
import { InboxHubView, type InboxHubTab } from './InboxHubView';
import { RoutinesPanel } from './RoutinesPanel';
import { WorkflowsView } from './WorkflowsView';

export type AutomationsTab = 'routines' | 'workflows' | 'mandates' | 'approvals';

export interface AutomationsViewProps {
  activeTab: AutomationsTab;
  onTabChange: (tab: AutomationsTab) => void;
  inboxTab: InboxHubTab;
  onInboxTabChange: (tab: InboxHubTab) => void;
  projects: Project[];
  repositories: Repository[];
  focusedProjectId?: string;
  missions: HerdrSession[];
  initialBrief?: { projectId: string; text: string };
  onBrain: (projectId: string, sessionId?: string) => void;
  approvals: Approval[];
  incidents: Incident[];
  notifications: TeamNotification[];
  tasks?: Task[];
  runs: AgentRun[];
  currentUser: UserPublic;
  runtime: MissionRuntimeBridge;
  onRefresh: () => Promise<void>;
  onOpenTask?: (task: Task) => void;
  onToast: (msg: string) => void;
  active: boolean;
}

export function AutomationsView({
  activeTab,
  onTabChange,
  inboxTab,
  onInboxTabChange,
  projects,
  repositories,
  focusedProjectId,
  missions,
  initialBrief,
  onBrain,
  approvals,
  incidents,
  notifications,
  tasks = [],
  runs,
  currentUser,
  runtime,
  onRefresh,
  onOpenTask,
  onToast,
  active,
}: AutomationsViewProps): ReactElement {
  const [showMandateSheet, setShowMandateSheet] = useState(false);
  const [mandateRepoId, setMandateRepoId] = useState(repositories[0]?.id ?? '');
  const [mandateTitle, setMandateTitle] = useState('');
  const [mandatePrompt, setMandatePrompt] = useState(
    'Continuously monitor CI failures, test regressions, and dependency vulnerabilities, opening scoped verified fixes.',
  );
  const [mandateInterval, setMandateInterval] = useState('300');
  const [mandateBudget, setMandateBudget] = useState('25');
  const [creatingMandate, setCreatingMandate] = useState(false);

  const pendingApprovalsCount =
    approvals.filter((a) => a.status === 'pending').length +
    runtime.workflows.filter((w) => w.currentStage === 'awaiting_authorization').length +
    incidents.filter((i) => i.status !== 'resolved').length;

  async function handleCreateMandate(e: FormEvent): Promise<void> {
    e.preventDefault();
    const targetRepoId = mandateRepoId || repositories[0]?.id;
    if (!targetRepoId) {
      onToast('Attach a repository first to assign a continuous mandate.');
      return;
    }
    setCreatingMandate(true);
    try {
      await api.createAutonomousMandate({
        repositoryId: targetRepoId,
        title: mandateTitle.trim() || undefined,
        mandatePrompt: mandatePrompt.trim(),
        intervalSeconds: Number(mandateInterval) || 300,
        maxCycleBudgetUsd: Number(mandateBudget) || 25,
      });
      setMandateTitle('');
      setShowMandateSheet(false);
      await Promise.all([runtime.onRefreshMission(), onRefresh()]);
      onToast('Continuous repository mandate activated.');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create mandate');
    } finally {
      setCreatingMandate(false);
    }
  }

  async function handleRunMandateNow(mandateId: string): Promise<void> {
    try {
      const res = await api.runMandateCycleNow(mandateId);
      await Promise.all([runtime.onRefreshMission(), onRefresh()]);
      onToast(res.summary);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to run mandate cycle');
    }
  }

  async function handleToggleMandateStatus(mandateId: string, nextStatus: 'active' | 'paused'): Promise<void> {
    try {
      await api.updateAutonomousMandate(mandateId, { status: nextStatus });
      await runtime.onRefreshMission();
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update mandate');
    }
  }

  return (
    <div className="kp-ag-auto-page">
      {activeTab !== 'approvals' && (
      <div className="kp-ag-auto-top">
        <h1 className="kp-ag-cust-title">Automations</h1>

        <div className="kp-ag-segmented" role="tablist" aria-label="Automations sections">
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'routines'}
            className={`kp-ag-seg-btn ${activeTab === 'routines' ? 'active' : ''}`}
            onClick={() => onTabChange('routines')}
          >
            Routines
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'workflows'}
            className={`kp-ag-seg-btn ${activeTab === 'workflows' ? 'active' : ''}`}
            onClick={() => onTabChange('workflows')}
          >
            Workflows
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'mandates'}
            className={`kp-ag-seg-btn ${activeTab === 'mandates' ? 'active' : ''}`}
            onClick={() => onTabChange('mandates')}
          >
            Mandates ({runtime.mandates.length})
          </button>
        </div>
      </div>
      )}

      {activeTab === 'routines' && (
        <RoutinesPanel projects={projects} focusedProjectId={focusedProjectId} active={active} />
      )}

      {/* Tab 1: Visual Workflows Canvas */}
      <div className="kp-ag-auto-canvas" hidden={activeTab !== 'workflows'}>
        <WorkflowsView
          projects={projects}
          missions={missions}
          focusedProjectId={focusedProjectId}
          onBrain={onBrain}
          initialBrief={initialBrief}
          active={active && activeTab === 'workflows'}
        />
      </div>

      {/* Tab 2: Continuous Mandates & Continuity Daemon */}
      {activeTab === 'mandates' && (
        <div className="kp-ag-auto-scroll">
          <div className="kp-view-page" style={{ paddingTop: 20 }}>
            {runtime.daemonState && (
              <Surface
                title="Background work"
                note={daemonLine(runtime.daemonState)}
                side={<StatePill state={runtime.daemonState.enabled ? 'ok' : 'off'}>{runtime.daemonState.enabled ? 'On' : 'Paused'}</StatePill>}
              >
                {runtime.canGovern && (
                  <div className="kp-sf-line kp-sf-foot">
                    <button
                      type="button"
                      className="cc-btn cc-btn-primary cc-btn-sm"
                      disabled={runtime.busy}
                      onClick={() => void runtime.onDaemonControl({ enabled: !runtime.daemonState?.enabled })}
                    >
                      {runtime.daemonState.enabled ? 'Pause' : 'Turn on'}
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={runtime.busy}
                      onClick={() => void runtime.onDaemonControl({ action: 'tick', forceDue: true })}
                    >
                      Run one cycle now
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={runtime.busy}
                      onClick={() => void runtime.onCrashRecovery()}
                    >
                      Look for work a crash left half done
                    </button>
                  </div>
                )}
              </Surface>
            )}

            <Surface
              title={`Mandates (${runtime.mandates.length})`}
              note="A standing order on a repository: Kepler watches its checks, its security notices and its drift, on a schedule."
              side={runtime.canManage && (
                <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowMandateSheet(true)}>
                  <Plus size={13} aria-hidden="true" />
                  <span>New mandate</span>
                </button>
              )}
            >
              {runtime.mandates.length === 0 ? (
                <p className="kp-sf-none">None yet.</p>
              ) : (
                <ul className="kp-sf-rows">
                  {runtime.mandates.map((m) => (
                    <SurfaceRow
                      key={m.id}
                      wrap
                      title={m.title}
                      note={[
                        `${m.repositoryFullName} · ${m.cyclesCompleted} cycles · ${m.signalsDetectedTotal} signals · $${m.spentBudgetUsd.toFixed(2)} of $${m.maxCycleBudgetUsd}`,
                        mandateWhy(m),
                        m.lastCycleSummary,
                      ].filter(Boolean).join(' · ')}
                    >
                      <StatePill state={m.status === 'active' ? 'ok' : m.status === 'paused' ? 'off' : 'bad'}>{mandateLabel(m.status)}</StatePill>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        disabled={runtime.busy || m.status === 'halted_budget'}
                        onClick={() => void handleRunMandateNow(m.id)}
                      >
                        Run now
                      </button>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        disabled={runtime.busy}
                        onClick={() => void handleToggleMandateStatus(m.id, m.status === 'active' ? 'paused' : 'active')}
                      >
                        {m.status === 'active' ? 'Pause' : 'Resume'}
                      </button>
                    </SurfaceRow>
                  ))}
                </ul>
              )}
            </Surface>

            <Surface title={`Signals (${runtime.signals.length})`} note="What the mandates found: failed checks, security notices and drift.">
              {runtime.signals.length === 0 ? (
                <p className="kp-sf-none">None yet.</p>
              ) : (
                <ul className="kp-sf-rows">
                  {runtime.signals.slice(0, 12).map((sig) => (
                    <SurfaceRow key={sig.id} title={sig.title} note={`${sig.source} · ${sig.status} · ${formatRelativeTime(sig.detectedAt)}`}>
                      <StatePill state={sig.severity === 'critical' || sig.severity === 'high' ? 'bad' : 'warn'}>{sig.severity}</StatePill>
                    </SurfaceRow>
                  ))}
                </ul>
              )}
            </Surface>
          </div>
        </div>
      )}

      {/* Tab 3: Approvals, Alerts, Incidents & Recent Agent Runs */}
      {activeTab === 'approvals' && (
        <div className="kp-ag-auto-scroll">
          <InboxHubView
            activeTab={inboxTab}
            onTabChange={onInboxTabChange}
            approvals={approvals}
            incidents={incidents}
            notifications={notifications}
            projects={projects}
            tasks={tasks}
            currentUser={currentUser}
            runtime={runtime}
            onRefresh={onRefresh}
            onOpenTask={onOpenTask}
            onToast={onToast}
          />
          {runs.length > 0 && (
            <div className="kp-view-page" style={{ paddingTop: 0 }}>
              <details className="kp-sf kp-sf-past">
                <summary>Past runs of every project ({runs.length})</summary>
                <ul className="kp-sf-rows">
                  {runs.slice(0, 8).map((run) => (
                    <SurfaceRow key={run.id} title={run.summary || run.branch || run.id} note={formatRelativeTime(run.startedAt)}>
                      <StepStateBadge status={run.unproven ? 'unproven' : run.status} detail={humanStatus(run.status)} />
                    </SurfaceRow>
                  ))}
                </ul>
              </details>
            </div>
          )}
        </div>
      )}

      <SideSheet
        open={showMandateSheet && runtime.canManage}
        title="New mandate"
        subtitle="A standing order on a repository. It runs by itself until you pause it."
        onClose={() => setShowMandateSheet(false)}
      >
        <form className="cc-stack-md" onSubmit={(e) => void handleCreateMandate(e)}>
          <label className="cc-field">
            <span className="cc-label">Repository</span>
            <select
              className="cc-select"
              value={mandateRepoId}
              onChange={(e) => setMandateRepoId(e.target.value)}
              required
            >
              <option value="">Choose a repository</option>
              {repositories.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.fullName} ({r.provider})
                </option>
              ))}
            </select>
          </label>
          <label className="cc-field">
            <span className="cc-label">Name</span>
            <input
              className="cc-input"
              placeholder="Continuous Quality & Security Guard"
              value={mandateTitle}
              onChange={(e) => setMandateTitle(e.target.value)}
            />
          </label>
          <label className="cc-field">
            <span className="cc-label">What to watch and what to do</span>
            <textarea
              className="cc-textarea"
              rows={4}
              value={mandatePrompt}
              onChange={(e) => setMandatePrompt(e.target.value)}
              required
            />
          </label>
          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
            <label className="cc-field">
              <span className="cc-label">Look every, in seconds</span>
              <input
                type="number"
                min={60}
                className="cc-input"
                value={mandateInterval}
                onChange={(e) => setMandateInterval(e.target.value)}
              />
            </label>
            <label className="cc-field">
              <span className="cc-label">At most per check, in dollars</span>
              <input
                type="number"
                min={1}
                className="cc-input"
                value={mandateBudget}
                onChange={(e) => setMandateBudget(e.target.value)}
              />
            </label>
          </div>
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <button type="button" className="cc-btn cc-btn-sm" onClick={() => setShowMandateSheet(false)}>
              Cancel
            </button>
            <button type="submit" className="cc-btn cc-btn-primary cc-btn-sm" disabled={creatingMandate}>
              {creatingMandate ? 'Starting…' : 'Start the mandate'}
            </button>
          </div>
        </form>
      </SideSheet>
    </div>
  );
}
