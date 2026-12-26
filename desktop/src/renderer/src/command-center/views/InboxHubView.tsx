import { useMemo, useState, type ReactElement } from 'react';
import { withInlineCode } from '../components/PlanDecisionCard';
import { AlertTriangle, Bell, Check, CheckSquare, RefreshCw, ShieldAlert, X } from 'lucide-react';
import type {
  Approval,
  Incident,
  Project,
  Task,
  TeamNotification,
  UserPublic,
} from '../../../../shared/commandCenter';
import { formatRelativeTime } from '../agentManagerHelpers';
import { needsYouEntries } from '../needsYou';
import { api, type PendingAction } from '../apiClient';
import { AttentionBadge } from '../components/AttentionBadge';
import { EmptyStateCard, StepStateBadge } from '../components/UiStates';
import type { MissionRuntimeBridge } from '../missionRuntimeTypes';
import { ApprovalsInboxView, approvalStatusLabel, canDecideApprovals } from './ApprovalsInboxView';

export type InboxHubTab = 'queue' | 'alerts' | 'incidents';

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
    () => needsYouEntries(approvals, projects, runtime.pendingActions),
    [approvals, projects, runtime.pendingActions],
  );
  const queueBadgeCount = queue.length;
  const unreadAlertsCount = notifications.filter((n) => !n.archived && !n.read).length;
  const openIncidentsCount = incidents.filter((i) => i.status !== 'resolved').length;
  const recentSignals = runtime.signals.slice(0, 10);

  /** The yes or no of the owner to what an answer in chat proposed or a lead asked. */
  async function decideAction(action: PendingAction, decision: 'confirm' | 'cancel'): Promise<void> {
    setDecidingId(`${action.turnId}:${action.index}`);
    setDecisionError('');
    try {
      const outcome = await api.confirmChatAction(action.turnId, action.index, decision);
      if (!outcome.ok) setDecisionError(outcome.message);
      onToast(outcome.message);
    } catch (err) {
      setDecisionError(err instanceof Error ? err.message : 'The answer was refused by the server');
    } finally {
      setDecidingId(null);
      await runtime.onRefreshMission();
    }
  }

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
                  Releases, money, customers, deletions and what an agent asks to do in the browser. One answer is for that request only.
                </span>
              </div>
            </div>
            {decisionError && <p className="kp-task-feedback is-bad" role="alert" style={{ margin: '0 16px 12px' }}>{decisionError}</p>}
            {queue.length === 0 ? (
              <p className="kp-needs-you-empty">Nothing needs you right now. Releases, money, customers and deletions of every project are asked here.</p>
            ) : (
              <div className="cc-row-list kp-needs-you-list">
                {queue.map((entry) => {
                  const status = entry.approval ? `Decision · ${approvalStatusLabel(entry.approval.status)}` : 'Your answer';
                  return (
                    <div key={entry.id} className="cc-row-item kp-needs-you-row">
                      <div style={{ minWidth: 0 }}>
                        <div className="cc-row-title kp-needs-you-title">
                          <AttentionBadge state="needs_you" label={status} />
                          <span>{withInlineCode(entry.title)}</span>
                        </div>
                        <div className="cc-row-meta">
                          {withInlineCode(entry.detail)}
                          {entry.at ? ` · ${formatRelativeTime(entry.at)}` : ''}
                        </div>
                      </div>
                      <div className="kp-needs-you-actions">
                        {entry.approval && (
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
                        {entry.action && (
                          <>
                            {entry.action.conversationId && (
                              <button
                                type="button"
                                className="cc-btn cc-btn-sm"
                                onClick={() => runtime.onOpenMissionItem('chat', entry.action!.conversationId!)}
                              >
                                Open chat
                              </button>
                            )}
                            <button
                              type="button"
                              className="cc-btn cc-btn-ok cc-btn-sm"
                              disabled={decidingId === entry.id}
                              onClick={() => void decideAction(entry.action!, 'confirm')}
                            >
                              <Check size={13} aria-hidden="true" /> Yes
                            </button>
                            <button
                              type="button"
                              className="cc-btn cc-btn-danger cc-btn-sm"
                              disabled={decidingId === entry.id}
                              onClick={() => void decideAction(entry.action!, 'cancel')}
                            >
                              <X size={13} aria-hidden="true" /> No
                            </button>
                          </>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          <details className="kp-inbox-history">
            <summary>Every request and past decision</summary>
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
