import { useMemo, useState, type FormEvent, type ReactElement } from 'react';
import { AlertTriangle, Archive, Check, CheckCheck, Plus, Search, X } from 'lucide-react';
import type {
  Approval,
  ApprovalType,
  Incident,
  IncidentSeverity,
  IncidentStatus,
  Project,
  RiskLevel,
  TeamNotification,
  UserPublic,
} from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { sliceWithShowMore } from '../uiPrimitives';
import { AttentionBadge, AttentionGlyph } from '../components/AttentionBadge';
import { EmptyStateCard, FilterChipBar, ListShowMore, SideSheet, StepStateBadge } from '../components/UiStates';

interface ApprovalsInboxViewProps {
  mode: 'approvals' | 'inbox';
  approvals: Approval[];
  incidents: Incident[];
  notifications: TeamNotification[];
  projects: Project[];
  currentUser: UserPublic;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  hideHeader?: boolean;
  section?: 'all' | 'approvals' | 'incidents';
}

const CAN_DECIDE_ROLES = new Set(['owner', 'admin', 'tech_lead', 'devops', 'reviewer']);
const DEFAULT_PAGE_SIZE = 15;

export function canDecideApprovals(user: UserPublic): boolean {
  return CAN_DECIDE_ROLES.has(user.role);
}

export function approvalAttention(status: Approval['status']): 'needs_you' | 'done' | 'waiting' | 'idle' {
  if (status === 'pending') return 'needs_you';
  if (status === 'approved') return 'done';
  if (status === 'expired') return 'waiting';
  return 'idle';
}

export function approvalStatusLabel(status: Approval['status']): string {
  return status.charAt(0).toUpperCase() + status.slice(1);
}

export function ApprovalsInboxView({
  mode,
  approvals,
  incidents,
  notifications,
  projects,
  currentUser,
  onRefresh,
  onToast,
  hideHeader = false,
  section = 'all',
}: ApprovalsInboxViewProps): ReactElement {
  const [decisionNotes, setDecisionNotes] = useState<Record<string, string>>({});
  const [showReqForm, setShowReqForm] = useState(false);
  const [showIncForm, setShowIncForm] = useState(false);

  // Approvals filter & search
  const [aprQuery, setAprQuery] = useState('');
  const [aprFilter, setAprFilter] = useState<string>('all');
  const [aprLimit, setAprLimit] = useState(DEFAULT_PAGE_SIZE);

  // Approval request state
  const [aprTitle, setAprTitle] = useState('');
  const [aprType, setAprType] = useState<ApprovalType>('deployment');
  const [aprResource, setAprResource] = useState('');
  const [aprRisk, setAprRisk] = useState<RiskLevel>('high');
  const [aprContext, setAprContext] = useState('');
  const [aprRationale, setAprRationale] = useState('');

  // Incident state
  const [incTitle, setIncTitle] = useState('');
  const [incSeverity, setIncSeverity] = useState<IncidentSeverity>('sev2');
  const [incImpact, setIncImpact] = useState('');
  const [incSummary, setIncSummary] = useState('');

  // Inbox filter & search
  const [inboxQuery, setInboxQuery] = useState('');
  const [inboxFilter, setInboxFilter] = useState<'unread' | 'assigned' | 'critical' | 'all' | 'archived'>('unread');
  const [inboxProject, setInboxProject] = useState('all');
  const [inboxLimit, setInboxLimit] = useState(DEFAULT_PAGE_SIZE);
  const [busy, setBusy] = useState(false);

  const canDecide = canDecideApprovals(currentUser);

  const filteredApprovals = useMemo(() => {
    const q = aprQuery.trim().toLowerCase();
    return approvals.filter((a) => {
      if (aprFilter !== 'all' && a.status !== aprFilter) return false;
      if (!q) return true;
      return `${a.title} ${a.resource} ${a.type} ${a.requesterName} ${a.context ?? ''}`.toLowerCase().includes(q);
    });
  }, [approvals, aprFilter, aprQuery]);

  const approvalSlice = useMemo(() => sliceWithShowMore(filteredApprovals, aprLimit), [filteredApprovals, aprLimit]);

  const projectScopedNotifs = useMemo(
    () => notifications.filter((n) => inboxProject === 'all' || n.projectId === inboxProject),
    [notifications, inboxProject],
  );

  const filteredNotifs = useMemo(() => {
    const q = inboxQuery.trim().toLowerCase();
    return projectScopedNotifs.filter((n) => {
      if (inboxFilter === 'archived') {
        if (!n.archived) return false;
      } else {
        if (n.archived) return false;
        if (inboxFilter === 'unread' && n.read) return false;
        if (inboxFilter === 'assigned' && n.assignedUserId !== currentUser.id) return false;
        if (inboxFilter === 'critical' && n.severity !== 'critical') return false;
      }
      if (!q) return true;
      return `${n.title} ${n.body} ${n.source} ${n.severity}`.toLowerCase().includes(q);
    });
  }, [projectScopedNotifs, inboxFilter, inboxQuery, currentUser.id]);

  const notifSlice = useMemo(() => sliceWithShowMore(filteredNotifs, inboxLimit), [filteredNotifs, inboxLimit]);

  async function handleCreateApproval(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      await api.createApproval({
        title: aprTitle,
        type: aprType,
        resource: aprResource,
        riskLevel: aprRisk,
        context: aprContext,
        rationale: aprRationale,
      });
      setAprTitle('');
      setAprResource('');
      setAprContext('');
      setAprRationale('');
      setShowReqForm(false);
      await onRefresh();
      onToast('Approval request submitted');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to request approval');
    } finally {
      setBusy(false);
    }
  }

  async function handleDecide(id: string, decision: 'approved' | 'rejected'): Promise<void> {
    try {
      await api.decideApproval(id, { decision, note: decisionNotes[id] || undefined });
      await onRefresh();
      onToast(`Approval ${decision}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Decision rejected by server');
    }
  }

  async function handleDeclareIncident(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      await api.createIncident({
        title: incTitle,
        severity: incSeverity,
        impact: incImpact,
        summary: incSummary,
      });
      setIncTitle('');
      setIncImpact('');
      setIncSummary('');
      setShowIncForm(false);
      await onRefresh();
      onToast('Incident declared');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to declare incident');
    } finally {
      setBusy(false);
    }
  }

  async function handleIncidentStatus(id: string, status: IncidentStatus): Promise<void> {
    try {
      await api.updateIncident(id, { status });
      await onRefresh();
      onToast(`Incident marked ${status}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update incident');
    }
  }

  if (mode === 'approvals') {
    const pendingCount = approvals.filter((a) => a.status === 'pending').length;
    const approvedCount = approvals.filter((a) => a.status === 'approved').length;
    const rejectedCount = approvals.filter((a) => a.status === 'rejected').length;
    const showApprovals = section !== 'incidents';
    const showIncidents = section !== 'approvals';

    return (
      <div className={hideHeader ? 'cc-stack-md' : 'kp-view-page'}>
        {!hideHeader ? (
          <header className="kp-view-header">
            <div>
              <h1 className="kp-view-title">Approvals &amp; Active Incidents</h1>
              <p className="kp-view-subtitle">
                Backend-authorized human decisions (role: <span className="cc-mono">{currentUser.role}</span> · {canDecide ? 'authorized to decide' : 'request-only'}).
              </p>
            </div>
            <div className="kp-view-actions">
              {showIncidents && (
                <button type="button" className="cc-btn" onClick={() => setShowIncForm(true)}>
                  <AlertTriangle size={13} aria-hidden="true" /> Declare Incident
                </button>
              )}
              {showApprovals && (
                <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowReqForm(true)}>
                  <Plus size={14} aria-hidden="true" /> Request Approval
                </button>
              )}
            </div>
          </header>
        ) : (
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <span className="cc-row-meta">
              Role: <span className="cc-mono">{currentUser.role}</span> · {canDecide ? 'authorized to decide' : 'request-only'}
            </span>
            <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
              {showIncidents && (
                <button type="button" className="cc-btn cc-btn-sm" onClick={() => setShowIncForm(true)}>
                  <AlertTriangle size={13} aria-hidden="true" /> Declare Incident
                </button>
              )}
              {showApprovals && (
                <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowReqForm(true)}>
                  <Plus size={14} aria-hidden="true" /> Request Approval
                </button>
              )}
            </div>
          </div>
        )}

        {showApprovals && (
          <div className="kp-view-toolbar">
            <label className="kp-search-field">
              <Search size={14} aria-hidden="true" />
              <input
                type="search"
                placeholder="Search approvals by title, resource, or requester..."
                value={aprQuery}
                onChange={(e) => {
                  setAprQuery(e.target.value);
                  setAprLimit(DEFAULT_PAGE_SIZE);
                }}
                aria-label="Search approvals"
              />
            </label>
            <FilterChipBar
              label="Filter approvals"
              activeId={aprFilter}
              onChange={(id) => {
                setAprFilter(id);
                setAprLimit(DEFAULT_PAGE_SIZE);
              }}
              chips={[
                { id: 'all', label: 'All', count: approvals.length },
                { id: 'pending', label: 'Pending', count: pendingCount },
                { id: 'approved', label: 'Approved', count: approvedCount },
                { id: 'rejected', label: 'Rejected', count: rejectedCount },
              ]}
            />
          </div>
        )}

        <SideSheet
          open={showReqForm}
          title="Request Approval"
          subtitle="Submit a gated deployment, merge, or policy decision for human review."
          onClose={() => setShowReqForm(false)}
        >
          <form onSubmit={handleCreateApproval} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div className="cc-field">
              <label className="cc-label">Approval Title</label>
              <input className="cc-input" placeholder="Promote API release to production" value={aprTitle} onChange={(e) => setAprTitle(e.target.value)} required />
            </div>
            <div className="cc-field">
              <label className="cc-label">Target Resource / Scope</label>
              <input className="cc-input cc-mono" placeholder="org/service-repo@main" value={aprResource} onChange={(e) => setAprResource(e.target.value)} required />
            </div>
            <div className="cc-grid-2">
              <div className="cc-field">
                <label className="cc-label">Decision Type</label>
                <select className="cc-select" value={aprType} onChange={(e) => setAprType(e.target.value as ApprovalType)}>
                  <option value="plan">Execution Plan</option>
                  <option value="pull_request">Pull Request Merge</option>
                  <option value="critical_file_edit">Critical File Edit</option>
                  <option value="deployment">Production Deployment</option>
                  <option value="access_change">Access / RBAC Change</option>
                  <option value="policy_change">Policy Change</option>
                </select>
              </div>
              <div className="cc-field">
                <label className="cc-label">Risk Level</label>
                <select className="cc-select" value={aprRisk} onChange={(e) => setAprRisk(e.target.value as RiskLevel)}>
                  <option value="low">Low</option>
                  <option value="medium">Medium</option>
                  <option value="high">High</option>
                  <option value="critical">Critical</option>
                </select>
              </div>
            </div>
            <div className="cc-field">
              <label className="cc-label">Technical Context</label>
              <textarea className="cc-textarea" value={aprContext} onChange={(e) => setAprContext(e.target.value)} placeholder="Diff summary, affected services, and verification runs" />
            </div>
            <div className="cc-field">
              <label className="cc-label">Rationale &amp; Rollback Plan</label>
              <textarea className="cc-textarea" value={aprRationale} onChange={(e) => setAprRationale(e.target.value)} placeholder="Why this change is safe and how to roll back" />
            </div>
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Submit Request</button>
              <button type="button" className="cc-btn" onClick={() => setShowReqForm(false)}>Cancel</button>
            </div>
          </form>
        </SideSheet>

        <SideSheet
          open={showIncForm}
          title="Declare Incident"
          subtitle="Open an operational incident so agents and reviewers pause risky changes."
          onClose={() => setShowIncForm(false)}
        >
          <form onSubmit={handleDeclareIncident} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div className="cc-field">
              <label className="cc-label">Incident Title</label>
              <input className="cc-input" placeholder="Elevated 5xx error rate on gateway" value={incTitle} onChange={(e) => setIncTitle(e.target.value)} required />
            </div>
            <div className="cc-field">
              <label className="cc-label">Severity</label>
              <select className="cc-select" value={incSeverity} onChange={(e) => setIncSeverity(e.target.value as IncidentSeverity)}>
                <option value="sev1">SEV-1 (Critical Outage)</option>
                <option value="sev2">SEV-2 (Major Degradation)</option>
                <option value="sev3">SEV-3 (Minor Impact)</option>
                <option value="sev4">SEV-4 (Low / Tracking)</option>
              </select>
            </div>
            <div className="cc-field">
              <label className="cc-label">Customer / Service Impact</label>
              <input className="cc-input" value={incImpact} onChange={(e) => setIncImpact(e.target.value)} placeholder="Deployment webhooks delayed" />
            </div>
            <div className="cc-field">
              <label className="cc-label">Initial Summary</label>
              <input className="cc-input" value={incSummary} onChange={(e) => setIncSummary(e.target.value)} placeholder="Observed during rollout" />
            </div>
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button type="submit" className="cc-btn cc-btn-danger" disabled={busy}>Declare Incident</button>
              <button type="button" className="cc-btn" onClick={() => setShowIncForm(false)}>Cancel</button>
            </div>
          </form>
        </SideSheet>

        {showApprovals && (
        <div className="cc-panel">
          <div className="cc-panel-head">
            <h2 className="cc-panel-title">Human Approvals (<span className="cc-num">{filteredApprovals.length}</span>)</h2>
          </div>
          {filteredApprovals.length === 0 ? (
            <EmptyStateCard
              title={approvals.length === 0 ? 'No approval requests' : 'No matching approvals'}
              description={
                approvals.length === 0
                  ? 'Deployment gates, critical edits, and agent plan approvals are routed here.'
                  : 'Reset your search or status filter to view all approval requests.'
              }
              actionLabel={approvals.length === 0 ? 'Request Approval' : 'Clear filters'}
              onAction={() => {
                if (approvals.length === 0) {
                  setShowReqForm(true);
                } else {
                  setAprQuery('');
                  setAprFilter('all');
                }
              }}
            />
          ) : (
            <>
              <div className="cc-row-list">
                {approvalSlice.visible.map((apr) => (
                  <div className="cc-row-item" key={apr.id} style={{ flexDirection: 'column', alignItems: 'stretch', gap: 8 }}>
                    <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: 12, flexWrap: 'wrap' }}>
                      <div>
                        <div className="cc-row-title">{apr.title}</div>
                        <div className="cc-row-meta">
                          {apr.type.replace('_', ' ')} · <span className="cc-mono">{apr.resource}</span> · requested by {apr.requesterName} ({apr.requesterType}) · {new Date(apr.createdAt).toLocaleString()}
                        </div>
                      </div>
                      <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
                        <StepStateBadge status={apr.riskLevel === 'critical' || apr.riskLevel === 'high' ? 'blocked' : 'waiting'} detail={`${apr.riskLevel} risk`} />
                        <AttentionBadge state={approvalAttention(apr.status)} label={approvalStatusLabel(apr.status)} />
                      </div>
                    </div>
                    {(apr.context || apr.rationale) && (
                      <div style={{ fontSize: 12, color: 'var(--cc-text-2)' }}>
                        {apr.context && <div><strong>Context:</strong> {apr.context}</div>}
                        {apr.rationale && <div><strong>Rationale:</strong> {apr.rationale}</div>}
                      </div>
                    )}
                    {apr.status === 'pending' ? (
                      <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
                        <input
                          className="cc-input"
                          style={{ maxWidth: 340 }}
                          placeholder="Optional decision rationale / audit note"
                          value={decisionNotes[apr.id] ?? ''}
                          onChange={(e) => setDecisionNotes((m) => ({ ...m, [apr.id]: e.target.value }))}
                          aria-label={`Audit note for ${apr.title}`}
                        />
                        <button type="button" className="cc-btn cc-btn-ok cc-btn-sm" onClick={() => void handleDecide(apr.id, 'approved')}>
                          <Check size={13} aria-hidden="true" /> Approve
                        </button>
                        <button type="button" className="cc-btn cc-btn-danger cc-btn-sm" onClick={() => void handleDecide(apr.id, 'rejected')}>
                          <X size={13} aria-hidden="true" /> Reject
                        </button>
                      </div>
                    ) : (
                      <div className="cc-row-meta">
                        Decided by {apr.decidedByName} at {apr.decidedAt ? new Date(apr.decidedAt).toLocaleString() : ''}
                        {apr.decisionNote ? ` · Note: ${apr.decisionNote}` : ''}
                      </div>
                    )}
                  </div>
                ))}
              </div>
              {approvalSlice.hasMore && (
                <ListShowMore
                  remaining={approvalSlice.remaining}
                  total={approvalSlice.total}
                  onShowMore={() => setAprLimit((n) => n + DEFAULT_PAGE_SIZE)}
                />
              )}
            </>
          )}
        </div>
        )}

        {showIncidents && (
        <div className="cc-panel">
          <div className="cc-panel-head">
            <h2 className="cc-panel-title">Incidents (<span className="cc-num">{incidents.length}</span>)</h2>
          </div>
          {incidents.length === 0 ? (
            <EmptyStateCard
              title="No active incidents"
              description="All monitored services are clear. Declare an incident if a rollout degrades production."
              actionLabel="Declare Incident"
              onAction={() => setShowIncForm(true)}
            />
          ) : (
            <div className="cc-row-list">
              {incidents.map((inc) => (
                <div className="cc-row-item" key={inc.id}>
                  <div>
                    <div className="cc-row-title">
                      <AttentionGlyph state={inc.status === 'resolved' ? 'done' : inc.status === 'mitigated' ? 'waiting' : 'needs_you'} />
                      <span className="cc-mono" style={{ color: 'var(--cc-danger)', marginLeft: 6, marginRight: 8 }}>{inc.severity.toUpperCase()}</span>
                      {inc.title}
                    </div>
                    <div className="cc-row-meta">
                      {inc.impact || inc.summary || 'No impact details'} · Opened {new Date(inc.createdAt).toLocaleString()}
                    </div>
                  </div>
                  <select
                    className="cc-select"
                    style={{ width: 155 }}
                    value={inc.status}
                    onChange={(e) => void handleIncidentStatus(inc.id, e.target.value as IncidentStatus)}
                    aria-label={`Status for incident ${inc.title}`}
                  >
                    <option value="open">Open</option>
                    <option value="investigating">Investigating</option>
                    <option value="mitigated">Mitigated</option>
                    <option value="resolved">Resolved</option>
                  </select>
                </div>
              ))}
            </div>
          )}
        </div>
        )}
      </div>
    );
  }

  // Team Inbox & Notifications
  async function markNotif(id: string, patch: { read?: boolean; archived?: boolean }): Promise<void> {
    await api.updateNotification(id, patch);
    await onRefresh();
  }

  async function markAllRead(): Promise<void> {
    await api.markAllNotificationsRead();
    await onRefresh();
    onToast('All notifications marked read');
  }

  const unreadCount = projectScopedNotifs.filter((n) => !n.archived && !n.read).length;
  const assignedCount = projectScopedNotifs.filter((n) => !n.archived && n.assignedUserId === currentUser.id).length;
  const criticalCount = projectScopedNotifs.filter((n) => !n.archived && n.severity === 'critical').length;
  const activeCount = projectScopedNotifs.filter((n) => !n.archived).length;
  const archivedCount = projectScopedNotifs.filter((n) => n.archived).length;

  return (
    <div className={hideHeader ? 'cc-stack-md' : 'kp-view-page'}>
      {!hideHeader ? (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Team Inbox &amp; Operational Alerts</h1>
            <p className="kp-view-subtitle">
              Events from GitHub, CI/CD failures, agent runs, approvals, and incidents.
            </p>
          </div>
          <div className="kp-view-actions">
            <select
              className="cc-select"
              style={{ width: 175 }}
              value={inboxProject}
              onChange={(e) => {
                setInboxProject(e.target.value);
                setInboxLimit(DEFAULT_PAGE_SIZE);
              }}
              aria-label="Filter inbox by project"
            >
              <option value="all">All Projects</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>{p.key}: {p.name}</option>
              ))}
            </select>
            <button type="button" className="cc-btn" onClick={() => void markAllRead()}>
              <CheckCheck size={13} aria-hidden="true" /> Mark All Read
            </button>
          </div>
        </header>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap' }}>
          <select
            className="cc-select"
            style={{ width: 175 }}
            value={inboxProject}
            onChange={(e) => {
              setInboxProject(e.target.value);
              setInboxLimit(DEFAULT_PAGE_SIZE);
            }}
            aria-label="Filter inbox by project"
          >
            <option value="all">All Projects</option>
            {projects.map((p) => (
              <option key={p.id} value={p.id}>{p.key}: {p.name}</option>
            ))}
          </select>
          <button type="button" className="cc-btn cc-btn-sm" onClick={() => void markAllRead()}>
            <CheckCheck size={13} aria-hidden="true" /> Mark All Read
          </button>
        </div>
      )}

      <div className="kp-view-toolbar">
        <label className="kp-search-field">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            placeholder="Search alerts by title, source, or details..."
            value={inboxQuery}
            onChange={(e) => {
              setInboxQuery(e.target.value);
              setInboxLimit(DEFAULT_PAGE_SIZE);
            }}
            aria-label="Search notifications"
          />
        </label>
        <FilterChipBar
          label="Filter notifications"
          activeId={inboxFilter}
          onChange={(id) => {
            setInboxFilter(id as 'unread' | 'assigned' | 'critical' | 'all' | 'archived');
            setInboxLimit(DEFAULT_PAGE_SIZE);
          }}
          chips={[
            { id: 'unread', label: 'Unread', count: unreadCount },
            { id: 'assigned', label: 'Assigned to Me', count: assignedCount },
            { id: 'critical', label: 'Critical', count: criticalCount },
            { id: 'all', label: 'All Active', count: activeCount },
            { id: 'archived', label: 'Archived', count: archivedCount },
          ]}
        />
      </div>

      <div className="cc-panel">
        {filteredNotifs.length === 0 ? (
          <EmptyStateCard
            title="Inbox is clear"
            description="No notifications match the active filter and project scope."
            actionLabel={inboxFilter !== 'all' || inboxQuery ? 'Show all active' : undefined}
            onAction={() => {
              setInboxFilter('all');
              setInboxQuery('');
            }}
          />
        ) : (
          <>
            <div className="cc-row-list">
              {notifSlice.visible.map((n) => (
                <div className="cc-row-item" key={n.id}>
                  <div>
                    <div className="cc-row-title" style={{ fontWeight: n.read ? 400 : 600 }}>
                      {n.title}
                    </div>
                    <div className="cc-row-meta">
                      <span className="cc-mono">{n.source}</span> · {n.severity} · {n.body} · {new Date(n.createdAt).toLocaleString()}
                    </div>
                  </div>
                  <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                    {!n.read && (
                      <button type="button" className="cc-btn cc-btn-sm" onClick={() => void markNotif(n.id, { read: true })}>
                        Read
                      </button>
                    )}
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm cc-btn-ghost"
                      onClick={() => void markNotif(n.id, { archived: !n.archived })}
                      title={n.archived ? 'Unarchive' : 'Archive'}
                      aria-label={n.archived ? `Unarchive ${n.title}` : `Archive ${n.title}`}
                    >
                      <Archive size={13} aria-hidden="true" />
                    </button>
                  </div>
                </div>
              ))}
            </div>
            {notifSlice.hasMore && (
              <ListShowMore
                remaining={notifSlice.remaining}
                total={notifSlice.total}
                onShowMore={() => setInboxLimit((n) => n + DEFAULT_PAGE_SIZE)}
              />
            )}
          </>
        )}
      </div>
    </div>
  );
}
