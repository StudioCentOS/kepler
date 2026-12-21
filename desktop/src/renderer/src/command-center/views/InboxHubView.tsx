import { useMemo, useState, type ReactElement } from 'react';
import { AlertTriangle, Bell, Check, CheckSquare, RefreshCw, ShieldAlert, X } from 'lucide-react';
import type {
  Approval,
  ClosedLoopWorkflow,
  HerdrSession,
  Incident,
  Project,
  Task,
  TeamNotification,
  UserPublic,
} from '../../../../shared/commandCenter';
import { formatRelativeTime } from '../agentManagerHelpers';
import {
  sessionAttention,
  taskAttention,
  taskStatusLabel,
  taskNeedsYou,
  type AttentionState,
} from '../agentStatus';
import { api } from '../apiClient';
import { sessionLabel } from '../liveSessions';
import { openTaskSession } from '../taskWorkspace';
import { AttentionBadge } from '../components/AttentionBadge';
import { EmptyStateCard, StepStateBadge } from '../components/UiStates';
import type { MissionRuntimeBridge } from '../missionRuntimeTypes';
import { ApprovalsInboxView, approvalStatusLabel, canDecideApprovals } from './ApprovalsInboxView';

export type InboxHubTab = 'queue' | 'alerts' | 'incidents';

export type NeedsYouKind = 'decision' | 'task' | 'session';

export interface NeedsYouEntry {
  kind: NeedsYouKind;
  id: string;
  title: string;
  detail: string;
  state: AttentionState;
  at: string;
  approval?: Approval;
  workflow?: ClosedLoopWorkflow;
  task?: Task;
  session?: HerdrSession;
}

/** The single Needs-you list: pending decisions first, then blocked/in-review tasks, then waiting sessions. */
export function needsYouEntries(
  approvals: Approval[],
  workflows: ClosedLoopWorkflow[],
  tasks: Task[],
  sessions: HerdrSession[],
  projects: Project[] = [],
): NeedsYouEntry[] {
  const projectName = (id?: string): string => projects.find((project) => project.id === id)?.name ?? '';
  const entries: NeedsYouEntry[] = [];

  for (const approval of approvals.filter((item) => item.status === 'pending')) {
    entries.push({
      kind: 'decision',
      id: approval.id,
      title: approval.title,
      detail: `${approval.type.replace('_', ' ')} · ${approval.resource} · requested by ${approval.requesterName}`,
      state: 'needs_you',
      at: approval.createdAt,
      approval,
    });
  }
  for (const workflow of workflows.filter((item) => item.currentStage === 'awaiting_authorization')) {
    entries.push({
      kind: 'decision',
      id: workflow.id,
      title: workflow.title,
      detail: `Approval gate · ${workflow.repositoryFullName}${workflow.approvalId ? ` · ${workflow.approvalId}` : ''}`,
      state: 'needs_you',
      at: workflow.updatedAt,
      workflow,
    });
  }
  for (const task of tasks.filter((item) => taskNeedsYou(item.status))) {
    entries.push({
      kind: 'task',
      id: task.id,
      title: `${task.key} · ${task.title}`,
      detail: [
        taskStatusLabel(task.status),
        projectName(task.projectId),
        task.status === 'blocked' && task.blockedReason ? task.blockedReason : '',
      ].filter(Boolean).join(' · '),
      state: taskAttention(task.status),
      at: task.updatedAt,
      task,
    });
  }
  for (const session of sessions) {
    const state = sessionAttention(session.state);
    const waiting = (state === 'needs_you' || state === 'waiting') && session.state !== 'failed';
    if (!waiting) continue;
    entries.push({
      kind: 'session',
      id: session.id,
      title: session.title,
      detail: [
        sessionLabel(session.state),
        session.cliName,
        session.repositoryFullName ?? projectName(session.projectId),
      ].filter(Boolean).join(' · '),
      state: state ?? 'waiting',
      at: session.lastActivityAt ?? session.updatedAt,
      session,
    });
  }
  return entries;
}

interface InboxHubViewProps {
  activeTab: InboxHubTab;
  onTabChange: (tab: InboxHubTab) => void;
  approvals: Approval[];
  incidents: Incident[];
  notifications: TeamNotification[];
  projects: Project[];
  tasks?: Task[];
  currentUser: UserPublic;
  runtime: MissionRuntimeBridge;
  onRefresh: () => Promise<void>;
  onOpenTask?: (task: Task) => void;
  onToast: (msg: string) => void;
}

export function InboxHubView({
  activeTab,
  onTabChange,
  approvals,
  incidents,
  notifications,
  projects,
  tasks = [],
  currentUser,
  runtime,
  onRefresh,
  onOpenTask,
  onToast,
}: InboxHubViewProps): ReactElement {
  const [decidingId, setDecidingId] = useState<string | null>(null);
  const [decisionError, setDecisionError] = useState('');
  const canDecide = canDecideApprovals(currentUser);
  const queue = useMemo(
    () => needsYouEntries(approvals, runtime.workflows, tasks, runtime.herdrSessions, projects),
    [approvals, runtime.workflows, tasks, runtime.herdrSessions, projects],
  );
  const queueBadgeCount = queue.length;
  const unreadAlertsCount = notifications.filter((n) => !n.archived && !n.read).length;
  const openIncidentsCount = incidents.filter((i) => i.status !== 'resolved').length;
  const recentSignals = runtime.signals.slice(0, 10);

  async function decideApproval(id: string, decision: 'approved' | 'rejected'): Promise<void> {
    setDecidingId(id);
    setDecisionError('');
    try {
      await api.decideApproval(id, { decision });
      await Promise.all([runtime.onRefreshMission(), onRefresh()]);
      onToast(`Approval ${decision}`);
    } catch (err) {
      const message = err instanceof Error ? err.message : 'Decision rejected by server';
      setDecisionError(message);
      onToast(message);
    } finally {
      setDecidingId(null);
    }
  }

  return (
    <div className="kp-view-page">
      <header className="kp-view-header">
        <div>
          <h1 className="kp-view-title">Inbox</h1>
          <p className="kp-view-subtitle">
            What is waiting for you. Alerts and incidents are in the other tabs.
          </p>
        </div>
        <div className="kp-view-actions">
          <button
            type="button"
            className="cc-btn cc-btn-sm"
            disabled={runtime.busy}
            onClick={() => void Promise.all([runtime.onRefreshMission(), onRefresh()])}
          >
            <RefreshCw size={13} aria-hidden="true" />
            <span>Refresh</span>
          </button>
        </div>
      </header>

      <div className="kp-hub-tabs" role="tablist" aria-label="Inbox sections">
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === 'queue'}
          className={`kp-hub-tab ${activeTab === 'queue' ? 'active' : ''}`}
          onClick={() => onTabChange('queue')}
        >
          <CheckSquare size={14} aria-hidden="true" />
          <span>Needs you</span>
          <span className="kp-hub-tab-count cc-num">{queueBadgeCount}</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === 'alerts'}
          className={`kp-hub-tab ${activeTab === 'alerts' ? 'active' : ''}`}
          onClick={() => onTabChange('alerts')}
        >
          <Bell size={14} aria-hidden="true" />
          <span>Alerts</span>
          <span className="kp-hub-tab-count cc-num">{unreadAlertsCount}</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === 'incidents'}
          className={`kp-hub-tab ${activeTab === 'incidents' ? 'active' : ''}`}
          onClick={() => onTabChange('incidents')}
        >
          <AlertTriangle size={14} aria-hidden="true" />
          <span>Incidents</span>
          <span className="kp-hub-tab-count cc-num">{openIncidentsCount}</span>
        </button>
      </div>

      {activeTab === 'queue' && (
        <div className="cc-stack-md">
          <section className="cc-panel kp-needs-you" aria-label="Needs you">
            <div className="cc-panel-head">
              <div>
                <h2 className="cc-panel-title">
                  Needs you (<span className="cc-num">{queue.length}</span>)
                </h2>
                <span className="cc-panel-sub">
                  Approve or reject here, or open the work behind it
                </span>
              </div>
            </div>
            {decisionError && <p className="kp-task-feedback is-bad" role="alert" style={{ margin: '0 16px 10px' }}>{decisionError}</p>}
            {queue.length === 0 ? (
              <p className="kp-needs-you-empty">Nothing needs you right now. New approvals, blocked tasks and waiting sessions will appear here.</p>
            ) : (
              <div className="cc-row-list kp-needs-you-list">
                {queue.map((entry) => {
                  const status =
                    entry.kind === 'task' && entry.task
                      ? taskStatusLabel(entry.task.status)
                      : entry.kind === 'session' && entry.session
                        ? sessionLabel(entry.session.state)
                        : entry.kind === 'decision' && entry.approval
                          ? `Decision · ${approvalStatusLabel(entry.approval.status)}`
                          : 'Approval gate';
                  return (
                    <div key={`${entry.kind}:${entry.id}`} className="cc-row-item kp-needs-you-row">
                      <div style={{ minWidth: 0 }}>
                        <div className="cc-row-title kp-needs-you-title">
                          <AttentionBadge state={entry.state} label={status} />
                          <span>{entry.title}</span>
                        </div>
                        <div className="cc-row-meta">
                          {entry.detail}
                          {entry.at ? ` · ${formatRelativeTime(entry.at)}` : ''}
                        </div>
                      </div>
                      <div className="kp-needs-you-actions">
                        {entry.kind === 'decision' && entry.approval && (
                          <>
                            {entry.approval.taskId && onOpenTask && tasks.some((task) => task.id === entry.approval!.taskId) && (
                              <button
                                type="button"
                                className="cc-btn cc-btn-sm"
                                onClick={() => onOpenTask(tasks.find((task) => task.id === entry.approval!.taskId)!)}
                              >
                                Open task
                              </button>
                            )}
                            {canDecide && (
                              <>
                                <button
                                  type="button"
                                  className="cc-btn cc-btn-ok cc-btn-sm"
                                  disabled={decidingId === entry.id}
                                  onClick={() => void decideApproval(entry.id, 'approved')}
                                >
                                  <Check size={13} aria-hidden="true" /> Approve
                                </button>
                                <button
                                  type="button"
                                  className="cc-btn cc-btn-danger cc-btn-sm"
                                  disabled={decidingId === entry.id}
                                  onClick={() => void decideApproval(entry.id, 'rejected')}
                                >
                                  <X size={13} aria-hidden="true" /> Reject
                                </button>
                              </>
                            )}
                          </>
                        )}
                        {entry.kind === 'decision' && entry.workflow && (
                          <>
                            <button
                              type="button"
                              className="cc-btn cc-btn-sm"
                              onClick={() => runtime.onOpenMissionItem('workflow', entry.workflow!.id)}
                            >
                              Open
                            </button>
                            {runtime.canApprove && (
                              <>
                                <button
                                  type="button"
                                  className="cc-btn cc-btn-primary cc-btn-sm"
                                  disabled={runtime.busy}
                                  onClick={() => void runtime.onAuthorizeWorkflow(entry.workflow!.id, 'approve')}
                                >
                                  Proceed
                                </button>
                                <button
                                  type="button"
                                  className="cc-btn cc-btn-danger cc-btn-sm"
                                  disabled={runtime.busy}
                                  onClick={() => void runtime.onAuthorizeWorkflow(entry.workflow!.id, 'reject')}
                                >
                                  Reject
                                </button>
                              </>
                            )}
                          </>
                        )}
                        {entry.kind === 'task' && entry.task && (
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm"
                            disabled={!onOpenTask}
                            onClick={() => onOpenTask?.(entry.task!)}
                          >
                            Open task
                          </button>
                        )}
                        {entry.kind === 'session' && entry.session && (
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm"
                            onClick={() => openTaskSession(entry.session!)}
                          >
                            Open session
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          <details className="kp-inbox-history">
            <summary>Past decisions and new requests</summary>
            <ApprovalsInboxView
              mode="approvals"
              section="approvals"
              hideHeader
              approvals={approvals}
              incidents={incidents}
              notifications={notifications}
              projects={projects}
              currentUser={currentUser}
              onRefresh={onRefresh}
              onToast={onToast}
            />
          </details>

          {recentSignals.length > 0 && (
            <section className="cc-panel" aria-label="Recent repository signals">
              <div className="cc-panel-head">
                <div>
                  <h2 className="cc-panel-title">
                    Repository Signals (<span className="cc-num">{recentSignals.length}</span>)
                  </h2>
                  <span className="cc-panel-sub">
                    CI checks, CVE notices, and workspace drift captured by autonomous mandates
                  </span>
                </div>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  onClick={runtime.onOpenMandates}
                >
                  Configure Mandates
                </button>
              </div>
              {recentSignals.length === 0 ? (
                <EmptyStateCard
                  icon={<ShieldAlert size={18} />}
                  title="No repository signals yet"
                  description="Assign a permanent mandate to monitor CI failures, CVEs, and drift automatically."
                  actionLabel="Configure Mandates"
                  onAction={runtime.onOpenMandates}
                />
              ) : (
                <div className="cc-row-list">
                  {recentSignals.map((sig) => (
                    <div key={sig.id} className="cc-row-item">
                      <div style={{ minWidth: 0 }}>
                        <div className="cc-row-title">{sig.title}</div>
                        <div className="cc-row-meta">
                          <span className="cc-mono">{sig.source}</span> · {sig.status} ·{' '}
                          {formatRelativeTime(sig.detectedAt)}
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
          )}
        </div>
      )}

      {activeTab === 'alerts' && (
        <ApprovalsInboxView
          mode="inbox"
          hideHeader
          approvals={approvals}
          incidents={incidents}
          notifications={notifications}
          projects={projects}
          currentUser={currentUser}
          onRefresh={onRefresh}
          onToast={onToast}
        />
      )}

      {activeTab === 'incidents' && (
        <ApprovalsInboxView
          mode="approvals"
          section="incidents"
          hideHeader
          approvals={approvals}
          incidents={incidents}
          notifications={notifications}
          projects={projects}
          currentUser={currentUser}
          onRefresh={onRefresh}
          onToast={onToast}
        />
      )}
    </div>
  );
}
