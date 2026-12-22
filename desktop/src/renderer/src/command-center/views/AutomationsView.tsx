import { useState, type FormEvent, type ReactElement } from 'react';
import {
  GitBranch,
  Play,
  Plus,
  Server,
  ShieldAlert,
  Wrench,
} from 'lucide-react';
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
import { daemonLine, mandateLabel, mandateWhy } from '../mandateText';
import { api } from '../apiClient';
import { EmptyStateCard, SideSheet, StepStateBadge } from '../components/UiStates';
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
  libraryHost: HTMLElement | null;
  propertiesHost: HTMLElement | null;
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
  libraryHost,
  propertiesHost,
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
          libraryHost={libraryHost}
          propertiesHost={propertiesHost}
          onBrain={onBrain}
          initialBrief={initialBrief}
          active={active && activeTab === 'workflows'}
        />
      </div>

      {/* Tab 2: Continuous Mandates & Continuity Daemon */}
      {activeTab === 'mandates' && (
        <div className="kp-ag-auto-scroll">
          <div className="kp-view-page" style={{ paddingTop: 18 }}>
            {runtime.daemonState && (
              <section className="cc-panel" aria-label="Continuity Daemon Control">
                <div className="cc-panel-head">
                  <div>
                    <h2 className="cc-panel-title" style={{ display: 'inline-flex', alignItems: 'center', gap: 7 }}>
                      <Server size={14} aria-hidden="true" />
                      <span>Headless Continuity Daemon</span>
                    </h2>
                    <span className="cc-panel-sub">
                      {daemonLine(runtime.daemonState)}
                    </span>
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                    <StepStateBadge
                      status={runtime.daemonState.enabled ? 'verified' : 'blocked'}
                      detail={runtime.daemonState.enabled ? 'Active' : 'Paused'}
                      label={runtime.daemonState.enabled ? 'Active' : 'Paused'}
                    />
                    {runtime.canGovern && (
                      <>
                        <button
                          type="button"
                          className="cc-btn cc-btn-primary cc-btn-sm"
                          disabled={runtime.busy}
                          onClick={() => void runtime.onDaemonControl({ enabled: !runtime.daemonState?.enabled })}
                        >
                          {runtime.daemonState.enabled ? 'Pause Daemon' : 'Enable Daemon'}
                        </button>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          disabled={runtime.busy}
                          onClick={() => void runtime.onDaemonControl({ action: 'tick', forceDue: true })}
                        >
                          <Play size={11} aria-hidden="true" />
                          <span>Run Tick</span>
                        </button>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          disabled={runtime.busy}
                          onClick={() => void runtime.onCrashRecovery()}
                        >
                          <Wrench size={11} aria-hidden="true" />
                          <span>Reconcile Recovery</span>
                        </button>
                      </>
                    )}
                  </div>
                </div>
              </section>
            )}

            <section className="cc-panel" aria-label="Repository Mandates">
              <div className="cc-panel-head">
                <div>
                  <h2 className="cc-panel-title">Continuous Repository Mandates</h2>
                  <span className="cc-panel-sub">
                    Autonomous watchers detecting CI checks, CVEs, and drift on scheduled intervals.
                  </span>
                </div>
                {runtime.canManage && (
                  <button
                    type="button"
                    className="cc-btn cc-btn-primary cc-btn-sm"
                    onClick={() => setShowMandateSheet(true)}
                  >
                    <Plus size={12} aria-hidden="true" />
                    <span>Assign Mandate</span>
                  </button>
                )}
              </div>

              {runtime.mandates.length === 0 ? (
                <EmptyStateCard
                  icon={<GitBranch size={18} />}
                  title="No continuous mandates assigned"
                  description="Assign a permanent repository mandate so Kepler monitors CI checks, dependency security, and drift automatically."
                  actionLabel={runtime.canManage ? 'Assign Mandate' : undefined}
                  onAction={runtime.canManage ? () => setShowMandateSheet(true) : undefined}
                />
              ) : (
                <div className="cc-row-list">
                  {runtime.mandates.map((m) => (
                    <div key={m.id} className="cc-row-item">
                      <div style={{ minWidth: 0 }}>
                        <div className="cc-row-title" style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                          <span>{m.title}</span>
                          <StepStateBadge
                            status={m.status === 'active' ? 'verified' : 'blocked'}
                            detail={humanStatus(m.status)}
                            label={mandateLabel(m.status)}
                          />
                        </div>
                        <div className="cc-row-meta cc-num">
                          <span className="cc-mono">{m.repositoryFullName}</span> · Cycles {m.cyclesCompleted} · Signals{' '}
                          {m.signalsDetectedTotal} · Budget ${m.spentBudgetUsd.toFixed(2)}/${m.maxCycleBudgetUsd}
                        </div>
                        {mandateWhy(m) && <div className="cc-row-meta" style={{ marginTop: 2 }}>{mandateWhy(m)}</div>}
                        {m.lastCycleSummary && (
                          <div className="cc-row-meta" style={{ marginTop: 2 }}>{m.lastCycleSummary}</div>
                        )}
                      </div>
                      <div style={{ display: 'flex', gap: 6, flexShrink: 0 }}>
                        <button
                          type="button"
                          className="cc-btn cc-btn-primary cc-btn-sm"
                          disabled={runtime.busy || m.status === 'halted_budget'}
                          onClick={() => void handleRunMandateNow(m.id)}
                        >
                          <Play size={11} aria-hidden="true" />
                          <span>Run Now</span>
                        </button>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          disabled={runtime.busy}
                          onClick={() =>
                            void handleToggleMandateStatus(m.id, m.status === 'active' ? 'paused' : 'active')
                          }
                        >
                          {m.status === 'active' ? 'Pause' : 'Resume'}
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </section>

            <section className="cc-panel" aria-label="Detected Repository Signals">
              <div className="cc-panel-head">
                <div>
                  <h2 className="cc-panel-title">Portfolio Signals (<span className="cc-num">{runtime.signals.length}</span>)</h2>
                  <span className="cc-panel-sub">Real-time CI, CVE, and runtime drift events awaiting or under remediation</span>
                </div>
              </div>
              {runtime.signals.length === 0 ? (
                <EmptyStateCard
                  icon={<ShieldAlert size={18} />}
                  title="All signals clear"
                  description="No repository anomalies or failed checks detected."
                />
              ) : (
                <div className="cc-row-list">
                  {runtime.signals.slice(0, 12).map((sig) => (
                    <div key={sig.id} className="cc-row-item">
                      <div style={{ minWidth: 0 }}>
                        <div className="cc-row-title">{sig.title}</div>
                        <div className="cc-row-meta">
                          <span className="cc-mono">{sig.source}</span> · {sig.status} · {formatRelativeTime(sig.detectedAt)}
                        </div>
                      </div>
                      <StepStateBadge
                        status={sig.severity === 'critical' || sig.severity === 'high' ? 'failed' : 'waiting_machine'}
                        detail={sig.severity}
                      />
                    </div>
                  ))}
                </div>
              )}
            </section>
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
              <section className="cc-panel" aria-label="Recent Agent Runs">
                <div className="cc-panel-head">
                  <div>
                    <h2 className="cc-panel-title">Recent Execution Runs (<span className="cc-num">{runs.length}</span>)</h2>
                    <span className="cc-panel-sub">Latest autonomous &amp; CLI execution history across repositories</span>
                  </div>
                </div>
                <div className="cc-row-list">
                  {runs.slice(0, 8).map((r) => (
                    <div key={r.id} className="cc-row-item">
                      <div style={{ minWidth: 0 }}>
                        <div className="cc-row-title">{r.summary || r.branch || r.id}</div>
                        <div className="cc-row-meta cc-mono">
                          {r.provider || 'kepler'} · {formatRelativeTime(r.startedAt)}
                        </div>
                      </div>
                      <StepStateBadge
                        status={r.status === 'succeeded' ? (r.unproven ? 'unproven' : 'verified') : r.status === 'failed' ? 'failed' : 'waiting_machine'}
                        detail={humanStatus(r.status)}
                      />
                    </div>
                  ))}
                </div>
              </section>
            </div>
          )}
        </div>
      )}

      <SideSheet
        open={showMandateSheet && runtime.canManage}
        title="Assign Permanent Mandate"
        subtitle="Attach continuous autonomous engineering governance to a repository."
        onClose={() => setShowMandateSheet(false)}
      >
        <form className="cc-stack-md" onSubmit={(e) => void handleCreateMandate(e)}>
          <select
            aria-label="Repository for mandate"
            className="cc-select"
            value={mandateRepoId}
            onChange={(e) => setMandateRepoId(e.target.value)}
            required
          >
            <option value="">Select repository...</option>
            {repositories.map((r) => (
              <option key={r.id} value={r.id}>
                {r.fullName} ({r.provider})
              </option>
            ))}
          </select>
          <input
            aria-label="Mandate title"
            className="cc-input"
            placeholder="Continuous Quality & Security Guard"
            value={mandateTitle}
            onChange={(e) => setMandateTitle(e.target.value)}
          />
          <textarea
            aria-label="Mandate instructions"
            className="cc-textarea"
            rows={4}
            value={mandatePrompt}
            onChange={(e) => setMandatePrompt(e.target.value)}
            required
          />
          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 8 }}>
            <input
              aria-label="Polling interval seconds"
              type="number"
              min={60}
              className="cc-input"
              placeholder="Interval (sec)"
              value={mandateInterval}
              onChange={(e) => setMandateInterval(e.target.value)}
            />
            <input
              aria-label="Max cycle budget USD"
              type="number"
              min={1}
              className="cc-input"
              placeholder="Max USD/cycle"
              value={mandateBudget}
              onChange={(e) => setMandateBudget(e.target.value)}
            />
          </div>
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <button type="button" className="cc-btn cc-btn-sm" onClick={() => setShowMandateSheet(false)}>
              Cancel
            </button>
            <button type="submit" className="cc-btn cc-btn-primary cc-btn-sm" disabled={creatingMandate}>
              {creatingMandate ? 'Activating…' : 'Activate Mandate'}
            </button>
          </div>
        </form>
      </SideSheet>
    </div>
  );
}
