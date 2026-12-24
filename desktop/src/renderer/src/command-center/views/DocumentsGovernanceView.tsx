import { useEffect, useMemo, useState, type FormEvent, type ReactElement } from 'react';
import { formatRelativeTime } from '../agentManagerHelpers';
import {
  CheckCircle2,
  Copy,
  Download,
  MailPlus,
  Plus,
  RefreshCw,
  Save,
  Search,
  Trash2,
  Unplug,
} from 'lucide-react';
import type {
  AuditEvent,
  AuditVerifyResult,
  BudgetLimit,
  DocumentCategory,
  DocumentSourceOfTruth,
  EngineeringVertical,
  GovernancePolicy,
  IntegrationId,
  IntegrationPublic,
  KnowledgeDocument,
  MemoryEntry,
  MemoryStatus,
  MemoryType,
  ModelRoute,
  ModelRouteProvider,
  ModelRouteResolution,
  Project,
  Repository,
  Role,
  TeamInvite,
  UserPublic,
} from '../../../../shared/commandCenter';
import { StatePill, Surface, SurfaceRow } from '../components/Surface';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { integrationRemoval, removal } from '../installSummary';
import { ModelRoutesPanel } from './ModelRoutesPanel';
import { ChatModelNow } from '../components/ChatModelNow';
import { MarkdownView } from '../MarkdownView';
import { sliceWithShowMore } from '../uiPrimitives';
import { EmptyStateCard, FilterChipBar, ListShowMore, SideSheet, StepStateBadge } from '../components/UiStates';

interface DocumentsGovernanceViewProps {
  mode: 'documents' | 'governance';
  documents: KnowledgeDocument[];
  memoryEntries: MemoryEntry[];
  verticals: EngineeringVertical[];
  modelRoutes: ModelRoute[];
  projects: Project[];
  repositories: Repository[];
  members: UserPublic[];
  integrations: IntegrationPublic[];
  policies: GovernancePolicy[];
  budgets: BudgetLimit[];
  auditLogs: AuditEvent[];
  currentUser: UserPublic;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  hideHeader?: boolean;
  forcedKnowledgeTab?: 'docs' | 'memory';
  forcedGovTab?: 'integrations' | 'team' | 'router' | 'policies' | 'audit';
  allowedGovTabs?: Array<'integrations' | 'team' | 'router' | 'policies' | 'audit'>;
  hideGovTabs?: boolean;
}

const ROLES: Role[] = ['owner', 'admin', 'tech_lead', 'developer', 'devops', 'reviewer', 'observer'];
const MEMORY_TYPES: MemoryType[] = [
  'organization',
  'project',
  'repository',
  'architecture',
  'architecture_decision',
  'engineering_decision',
  'best_practice',
  'lesson_learned',
  'coding_convention',
  'security_guardrail',
  'technical_debt',
  'agent',
  'run_history',
  'operational_knowledge',
  'user_preference',
];

export function DocumentsGovernanceView({
  mode,
  documents,
  memoryEntries,
  verticals,
  modelRoutes,
  projects,
  repositories,
  members,
  integrations,
  policies,
  budgets,
  auditLogs,
  currentUser,
  onRefresh,
  onToast,
  hideHeader = false,
  forcedKnowledgeTab,
  forcedGovTab,
  allowedGovTabs,
  hideGovTabs = false,
}: DocumentsGovernanceViewProps): ReactElement {
  // Knowledge sub-tab (Documents vs Central Brain Memory)
  const { ask, question } = useAsk();
  const [knowledgeTabState, setKnowledgeTabState] = useState<'docs' | 'memory'>(forcedKnowledgeTab ?? 'docs');
  const knowledgeTab = forcedKnowledgeTab ?? knowledgeTabState;
  const setKnowledgeTab = setKnowledgeTabState;

  // Documents state
  const [selectedDocId, setSelectedDocId] = useState<string | null>(null);
  const [showNewDoc, setShowNewDoc] = useState(false);
  const [docTitle, setDocTitle] = useState('');
  const [docCategory, setDocCategory] = useState<DocumentCategory>('adr');
  const [docSource, setDocSource] = useState<DocumentSourceOfTruth>('repository');
  const [docSourceUrl, setDocSourceUrl] = useState('');
  const [docProjectId, setDocProjectId] = useState('');
  const [docRepoId, setDocRepoId] = useState('');
  const [docContent, setDocContent] = useState('# Context\n\n## Decision\n\n## Consequences\n');
  const [editDraft, setEditDraft] = useState<string | null>(null);

  // Central Brain Memory state
  const [showNewMem, setShowNewMem] = useState(false);
  const [memTypeFilter, setMemTypeFilter] = useState<string>('');
  const [memTitle, setMemTitle] = useState('');
  const [memType, setMemType] = useState<MemoryType>('engineering_decision');
  const [memStatus, setMemStatus] = useState<MemoryStatus>('active');
  const [memProjectId, setMemProjectId] = useState('');
  const [memVerticalId, setMemVerticalId] = useState('');
  const [memSource, setMemSource] = useState('');
  const [memContent, setMemContent] = useState('');
  const [supersedeId, setSupersedeId] = useState<string | null>(null);
  const [supersedeContent, setSupersedeContent] = useState('');

  // Governance tabs
  const visibleGovTabs = allowedGovTabs && allowedGovTabs.length > 0
    ? allowedGovTabs
    : (['integrations', 'team', 'router', 'policies', 'audit'] as const);
  const [govTabState, setGovTabState] = useState<'integrations' | 'team' | 'router' | 'policies' | 'audit'>(
    forcedGovTab ?? visibleGovTabs[0],
  );
  const govTab = forcedGovTab ?? (visibleGovTabs.includes(govTabState) ? govTabState : visibleGovTabs[0]);
  const setGovTab = setGovTabState;
  const [intEdits, setIntEdits] = useState<Record<string, { endpointUrl: string; secret: string }>>({});
  const [testingInt, setTestingInt] = useState<string | null>(null);

  // Model Router form
  const [rtName, setRtName] = useState('');
  const [rtProvider, setRtProvider] = useState<ModelRouteProvider>('openhands');
  const [rtModelId, setRtModelId] = useState('');
  const [rtComplexity, setRtComplexity] = useState<'any' | 'low' | 'medium' | 'high'>('any');
  const [rtCostTier, setRtCostTier] = useState<'low' | 'medium' | 'high'>('medium');
  const [rtLatencyTier, setRtLatencyTier] = useState<'fast' | 'balanced' | 'deep'>('balanced');
  const [rtConfigured, setRtConfigured] = useState(true);
  const [rtFallbackId, setRtFallbackId] = useState('');
  const [rtResolution, setRtResolution] = useState<ModelRouteResolution | null>(null);

  // Add Member & Team Invites
  const [memName, setMemName] = useState('');
  const [memEmail, setMemEmail] = useState('');
  const [memPass, setMemPass] = useState('');
  const [memRole, setMemRole] = useState<Role>('developer');
  const [invites, setInvites] = useState<TeamInvite[]>([]);
  const [inviteEmail, setInviteEmail] = useState('');
  const [inviteRole, setInviteRole] = useState<Role>('developer');
  const [createdInviteToken, setCreatedInviteToken] = useState<string | null>(null);

  // Add Budget
  const [bdgScope, setBdgScope] = useState('');
  const [bdgLimit, setBdgLimit] = useState('500');
  const [busy, setBusy] = useState(false);
  const [auditVerify, setAuditVerify] = useState<AuditVerifyResult | null>(null);

  // SideSheet toggles for governance forms
  const [showAddMemberSheet, setShowAddMemberSheet] = useState(false);
  const [showAddRouteSheet, setShowAddRouteSheet] = useState(false);
  const [showAddBudgetSheet, setShowAddBudgetSheet] = useState(false);

  // Search, filter & pagination state
  const [docQuery, setDocQuery] = useState('');
  const [docCategoryFilter, setDocCategoryFilter] = useState('all');
  const [docLimit, setDocLimit] = useState(15);

  const [memQuery, setMemQuery] = useState('');
  const [memLimit, setMemLimit] = useState(15);

  const [auditQuery, setAuditQuery] = useState('');
  const [auditOutcomeFilter, setAuditOutcomeFilter] = useState('all');
  const [auditLimit, setAuditLimit] = useState(20);

  const filteredDocs = useMemo(() => {
    const q = docQuery.trim().toLowerCase();
    return documents.filter((d) => {
      if (docCategoryFilter !== 'all' && d.category !== docCategoryFilter) return false;
      if (!q) return true;
      return `${d.title} ${d.category} ${d.sourceOfTruth} ${d.updatedByName}`.toLowerCase().includes(q);
    });
  }, [documents, docCategoryFilter, docQuery]);

  const docSlice = useMemo(() => sliceWithShowMore(filteredDocs, docLimit), [filteredDocs, docLimit]);

  const filteredMemories = useMemo(() => {
    const q = memQuery.trim().toLowerCase();
    return memoryEntries.filter((m) => {
      if (memTypeFilter && m.type !== memTypeFilter) return false;
      if (!q) return true;
      return `${m.title} ${m.content} ${m.type} ${m.source} ${m.author}`.toLowerCase().includes(q);
    });
  }, [memoryEntries, memTypeFilter, memQuery]);

  const memSlice = useMemo(() => sliceWithShowMore(filteredMemories, memLimit), [filteredMemories, memLimit]);

  const filteredAuditLogs = useMemo(() => {
    const q = auditQuery.trim().toLowerCase();
    return auditLogs.filter((ev) => {
      if (auditOutcomeFilter !== 'all' && ev.outcome !== auditOutcomeFilter) return false;
      if (!q) return true;
      return `${ev.actorEmail} ${ev.actorRole} ${ev.action} ${ev.details} ${ev.outcome}`.toLowerCase().includes(q);
    });
  }, [auditLogs, auditOutcomeFilter, auditQuery]);

  const auditSlice = useMemo(() => sliceWithShowMore(filteredAuditLogs, auditLimit), [filteredAuditLogs, auditLimit]);

  useEffect(() => {
    if (mode !== 'governance' || govTab !== 'team') return;
    void api
      .listTeamInvites()
      .then((res) => setInvites(res.invites))
      .catch(() => undefined);
  }, [mode, govTab]);

  async function handleCreateInvite(e: FormEvent): Promise<void> {
    e.preventDefault();
    if (!inviteEmail.trim()) return;
    setBusy(true);
    try {
      const res = await api.createTeamInvite({ email: inviteEmail.trim(), role: inviteRole, ttlHours: 72 });
      setInvites((prev) => [res.invite, ...prev]);
      setCreatedInviteToken(res.inviteToken);
      setInviteEmail('');
      onToast(`Created 72h invite for ${res.invite.email} (${res.invite.role}). Copy the one-time token below.`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create team invite');
    } finally {
      setBusy(false);
    }
  }

  async function handleRevokeInvite(invite: TeamInvite): Promise<void> {
    setBusy(true);
    try {
      await api.revokeTeamInvite(invite.id);
      setInvites((prev) => prev.filter((item) => item.id !== invite.id));
      onToast(`Revoked invite for ${invite.email}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to revoke invite');
    } finally {
      setBusy(false);
    }
  }

  async function handleExportBackup(): Promise<void> {
    setBusy(true);
    try {
      const data = await api.exportGovernanceBackup();
      const blob = new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = `kepler-backup-${data.exportedAt.slice(0, 10)}.json`;
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
      onToast(`Exported redacted workspace backup (schema v${data.schemaVersion}).`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to export backup');
    } finally {
      setBusy(false);
    }
  }

  async function handleCreateDoc(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      const { document } = await api.createDocument({
        title: docTitle,
        category: docCategory,
        sourceOfTruth: docSource,
        sourceUrl: docSourceUrl || undefined,
        projectId: docProjectId || undefined,
        repositoryId: docRepoId || undefined,
        contentMarkdown: docContent,
      });
      setDocTitle('');
      setShowNewDoc(false);
      setSelectedDocId(document.id);
      setEditDraft(null);
      await onRefresh();
      onToast(`Saved document "${document.title}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create document');
    } finally {
      setBusy(false);
    }
  }

  async function handleSaveDoc(doc: KnowledgeDocument): Promise<void> {
    if (editDraft === null) return;
    try {
      await api.updateDocument(doc.id, { contentMarkdown: editDraft });
      setEditDraft(null);
      await onRefresh();
      onToast('Document updated');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to save document');
    }
  }

  async function handleDeleteDoc(doc: KnowledgeDocument): Promise<void> {
    try {
      await api.deleteDocument(doc.id);
      if (selectedDocId === doc.id) setSelectedDocId(null);
      setEditDraft(null);
      await onRefresh();
      onToast(`Deleted document "${doc.title}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete document');
    }
  }

  async function handleCreateMemory(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      const { entry } = await api.createMemoryEntry({
        title: memTitle,
        type: memType,
        status: memStatus,
        projectId: memProjectId || undefined,
        verticalId: memVerticalId || undefined,
        source: memSource || `manual:${currentUser.email}`,
        content: memContent,
      });
      setMemTitle('');
      setMemContent('');
      setMemSource('');
      setShowNewMem(false);
      await onRefresh();
      onToast(`Recorded ${entry.type} memory "${entry.title}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create memory entry');
    } finally {
      setBusy(false);
    }
  }

  async function handleSupersedeMemory(entry: MemoryEntry): Promise<void> {
    if (!supersedeContent.trim()) return;
    setBusy(true);
    try {
      const res = await api.updateMemoryEntry(entry.id, {
        content: supersedeContent,
        supersede: true,
        status: 'approved_decision',
      });
      setSupersedeId(null);
      setSupersedeContent('');
      await onRefresh();
      onToast(`Created version v${res.entry.version} superseding ${entry.id}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to supersede memory');
    } finally {
      setBusy(false);
    }
  }

  async function handleInvalidateMemory(entry: MemoryEntry): Promise<void> {
    try {
      await api.invalidateMemoryEntry(entry.id, `Marked obsolete by ${currentUser.email}`);
      await onRefresh();
      onToast(`Invalidated memory "${entry.title}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to invalidate memory');
    }
  }

  if (mode === 'documents') {
    const activeDoc = filteredDocs.find((d) => d.id === selectedDocId) ?? filteredDocs[0] ?? documents[0] ?? null;

    return (
      <div className={hideHeader ? 'cc-stack-md' : 'kp-view-page'}>
        {!hideHeader ? (
          <header className="kp-view-header">
            <div>
              <h1 className="kp-view-title">Knowledge &amp; Central Brain Memory</h1>
              <p className="kp-view-subtitle">
                Engineering documents (ADRs, runbooks) and structured versioned Brain Memory with provenance and project isolation.
              </p>
            </div>
            <div className="kp-view-actions">
              {!forcedKnowledgeTab && (
                <div className="cc-tabs">
                  <button type="button" className={`cc-tab ${knowledgeTab === 'docs' ? 'active' : ''}`} onClick={() => setKnowledgeTab('docs')}>
                    Documents ({documents.length})
                  </button>
                  <button type="button" className={`cc-tab ${knowledgeTab === 'memory' ? 'active' : ''}`} onClick={() => setKnowledgeTab('memory')}>
                    Central Brain Memory ({memoryEntries.length})
                  </button>
                </div>
              )}
              {knowledgeTab === 'docs' ? (
                <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowNewDoc(true)}>
                  <Plus size={14} aria-hidden="true" /> New Document
                </button>
              ) : (
                <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowNewMem(true)}>
                  <Plus size={14} aria-hidden="true" /> Record Memory
                </button>
              )}
            </div>
          </header>
        ) : (
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap' }}>
            {!forcedKnowledgeTab && (
              <div className="cc-tabs">
                <button type="button" className={`cc-tab ${knowledgeTab === 'docs' ? 'active' : ''}`} onClick={() => setKnowledgeTab('docs')}>
                  Documents ({documents.length})
                </button>
                <button type="button" className={`cc-tab ${knowledgeTab === 'memory' ? 'active' : ''}`} onClick={() => setKnowledgeTab('memory')}>
                  Central Brain Memory ({memoryEntries.length})
                </button>
              </div>
            )}
            {knowledgeTab === 'docs' ? (
              <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowNewDoc(true)}>
                <Plus size={14} aria-hidden="true" /> New Document
              </button>
            ) : (
              <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowNewMem(true)}>
                <Plus size={14} aria-hidden="true" /> Record Memory
              </button>
            )}
          </div>
        )}

        <SideSheet
          open={showNewMem}
          title="Record Memory"
          subtitle="Save an architectural decision, constraint, or lesson to Central Brain Memory."
          onClose={() => setShowNewMem(false)}
        >
          <form onSubmit={handleCreateMemory} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <label className="cc-field">
              <span className="cc-label">Memory Title</span>
              <input className="cc-input" placeholder="ADR: All production rollouts require V04 Security Gate" value={memTitle} onChange={(e) => setMemTitle(e.target.value)} required />
            </label>
            <div className="cc-grid-2">
              <label className="cc-field">
                <span className="cc-label">Memory Type</span>
                <select className="cc-select" value={memType} onChange={(e) => setMemType(e.target.value as MemoryType)}>
                  {MEMORY_TYPES.map((t) => (
                    <option key={t} value={t}>{t.replace('_', ' ')}</option>
                  ))}
                </select>
              </label>
              <label className="cc-field">
                <span className="cc-label">Decision Status</span>
                <select className="cc-select" value={memStatus} onChange={(e) => setMemStatus(e.target.value as MemoryStatus)}>
                  <option value="active">Active Knowledge</option>
                  <option value="approved_decision">Approved Decision (immutable, supersede only)</option>
                </select>
              </label>
            </div>
            <label className="cc-field">
              <span className="cc-label">Project Scope (isolated per project)</span>
              <select className="cc-select" value={memProjectId} onChange={(e) => setMemProjectId(e.target.value)}>
                <option value="">Organization-wide</option>
                {projects.map((p) => <option key={p.id} value={p.id}>{p.key}: {p.name}</option>)}
              </select>
            </label>
            <div className="cc-grid-2">
              <label className="cc-field">
                <span className="cc-label">Vertical</span>
                <select className="cc-select" value={memVerticalId} onChange={(e) => setMemVerticalId(e.target.value)}>
                  <option value="">No specific vertical</option>
                  {verticals.map((v) => <option key={v.id} value={v.id}>{v.code} {v.name}</option>)}
                </select>
              </label>
              <label className="cc-field">
                <span className="cc-label">Source Provenance</span>
                <input className="cc-input" placeholder="e.g. ADR-012 / PR #44" value={memSource} onChange={(e) => setMemSource(e.target.value)} />
              </label>
            </div>
            <label className="cc-field">
              <span className="cc-label">Content (secrets are automatically redacted server-side)</span>
              <textarea className="cc-textarea" style={{ minHeight: 110 }} value={memContent} onChange={(e) => setMemContent(e.target.value)} required />
            </label>
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Save Memory Entry</button>
              <button type="button" className="cc-btn" onClick={() => setShowNewMem(false)}>Cancel</button>
            </div>
          </form>
        </SideSheet>

        <SideSheet
          open={showNewDoc}
          title="New Document"
          subtitle="Author an engineering ADR, runbook, or operational checklist in Markdown."
          onClose={() => setShowNewDoc(false)}
        >
          <form onSubmit={handleCreateDoc} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <label className="cc-field">
              <span className="cc-label">Document Title</span>
              <input className="cc-input" placeholder="ADR-014: Control Plane Cutover" value={docTitle} onChange={(e) => setDocTitle(e.target.value)} required />
            </label>
            <div className="cc-grid-2">
              <label className="cc-field">
                <span className="cc-label">Category</span>
                <select className="cc-select" value={docCategory} onChange={(e) => setDocCategory(e.target.value as DocumentCategory)}>
                  <option value="adr">ADR</option>
                  <option value="runbook">Runbook</option>
                  <option value="incident_report">Incident Report</option>
                  <option value="deployment_notes">Deployment Notes</option>
                  <option value="checklist">Operational Checklist</option>
                </select>
              </label>
              <label className="cc-field">
                <span className="cc-label">Official Source of Truth</span>
                <select className="cc-select" value={docSource} onChange={(e) => setDocSource(e.target.value as DocumentSourceOfTruth)}>
                  <option value="repository">Git Repository</option>
                  <option value="eros">EROS Control Plane</option>
                  <option value="local">Local Workspace</option>
                </select>
              </label>
            </div>
            <div className="cc-grid-2">
              <label className="cc-field">
                <span className="cc-label">Project (optional)</span>
                <select className="cc-select" value={docProjectId} onChange={(e) => setDocProjectId(e.target.value)}>
                  <option value="">No project</option>
                  {projects.map((p) => <option key={p.id} value={p.id}>{p.key}</option>)}
                </select>
              </label>
              <label className="cc-field">
                <span className="cc-label">Repository (optional)</span>
                <select className="cc-select" value={docRepoId} onChange={(e) => setDocRepoId(e.target.value)}>
                  <option value="">No repo</option>
                  {repositories.map((r) => <option key={r.id} value={r.id}>{r.fullName}</option>)}
                </select>
              </label>
            </div>
            <label className="cc-field">
              <span className="cc-label">Canonical Source URL (optional)</span>
              <input className="cc-input" placeholder="https://github.com/org/repo/blob/main/docs/adr-014.md" value={docSourceUrl} onChange={(e) => setDocSourceUrl(e.target.value)} />
            </label>
            <label className="cc-field">
              <span className="cc-label">Markdown Content</span>
              <textarea className="cc-textarea cc-mono" style={{ minHeight: 160 }} value={docContent} onChange={(e) => setDocContent(e.target.value)} />
            </label>
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Create Document</button>
              <button type="button" className="cc-btn" onClick={() => setShowNewDoc(false)}>Cancel</button>
            </div>
          </form>
        </SideSheet>

        {knowledgeTab === 'memory' ? (
          <>
            <div className="kp-view-toolbar">
              <label className="kp-search-field">
                <Search size={14} aria-hidden="true" />
                <input
                  type="search"
                  placeholder="Search Brain memory by title, content, or source..."
                  value={memQuery}
                  onChange={(e) => {
                    setMemQuery(e.target.value);
                    setMemLimit(15);
                  }}
                  aria-label="Search memory entries"
                />
              </label>
              <select
                className="cc-select"
                style={{ width: 220 }}
                value={memTypeFilter}
                onChange={(e) => {
                  setMemTypeFilter(e.target.value);
                  setMemLimit(15);
                }}
                aria-label="Filter memory type"
              >
                <option value="">All {MEMORY_TYPES.length} memory types ({memoryEntries.length})</option>
                {MEMORY_TYPES.map((t) => (
                  <option key={t} value={t}>
                    {t.replace(/_/g, ' ')} ({memoryEntries.filter((m) => m.type === t).length})
                  </option>
                ))}
              </select>
            </div>

            <div className="cc-panel">
              <div className="cc-panel-head" style={{ flexWrap: 'wrap' }}>
                <div>
                  <h2 className="cc-panel-title">Structured Brain Memory ({filteredMemories.length})</h2>
                  <span className="cc-panel-sub">Approved decisions cannot be overwritten silently; use Supersede to create a versioned successor.</span>
                </div>
              </div>
              {filteredMemories.length === 0 ? (
                <EmptyStateCard
                  title={memoryEntries.length === 0 ? 'No memory entries recorded' : 'No matching memory entries'}
                  description={
                    memoryEntries.length === 0
                      ? 'Record engineering decisions, architecture constraints, or complete a Brain plan to populate Central Memory.'
                      : 'Clear your search query or memory type filter to view all entries.'
                  }
                  actionLabel={memoryEntries.length === 0 ? 'Record Memory' : 'Reset filters'}
                  onAction={() => {
                    if (memoryEntries.length === 0) {
                      setShowNewMem(true);
                    } else {
                      setMemQuery('');
                      setMemTypeFilter('');
                    }
                  }}
                />
              ) : (
                <>
                  <div className="cc-row-list">
                    {memSlice.visible.map((entry) => {
                      const proj = projects.find((p) => p.id === entry.projectId);
                      const vert = verticals.find((v) => v.id === entry.verticalId);
                      return (
                        <div className="cc-row-item" key={entry.id} style={{ flexDirection: 'column', gap: 8 }}>
                          <div style={{ width: '100%', display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: 12, flexWrap: 'wrap' }}>
                            <div>
                              <div className="cc-row-title">
                                {entry.title}{' '}
                                <span className="cc-row-meta cc-mono">v{entry.version} · {entry.type.replace('_', ' ')}</span>
                              </div>
                              <div className="cc-row-meta">
                                Scope: {proj ? proj.key : entry.scope}
                                {vert ? ` · ${vert.code} ${vert.name}` : ''}
                                {' · '}Source: {entry.source} · Author: {entry.author}
                              </div>
                            </div>
                            <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                              <StepStateBadge
                                status={entry.status === 'approved_decision' ? 'completed' : entry.status === 'invalidated' ? 'blocked' : 'ready'}
                                detail={entry.status.replace('_', ' ')}
                              />
                              {entry.status === 'approved_decision' && (
                                <button
                                  type="button"
                                  className="cc-btn cc-btn-sm"
                                  onClick={() => {
                                    setSupersedeId(entry.id);
                                    setSupersedeContent(entry.content);
                                  }}
                                >
                                  Supersede (v{entry.version + 1})
                                </button>
                              )}
                              {entry.status !== 'invalidated' && (
                                <button type="button" className="cc-btn cc-btn-sm cc-btn-ghost" onClick={() => void handleInvalidateMemory(entry)}>
                                  Invalidate
                                </button>
                              )}
                            </div>
                          </div>
                          <div style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)', whiteSpace: 'pre-wrap' }}>{entry.content}</div>
                          {supersedeId === entry.id && (
                            <div style={{ width: '100%', marginTop: 8, padding: 12, border: '1px solid var(--cc-border)', borderRadius: 'var(--cc-radius-sm)', background: 'var(--cc-surface-2)' }}>
                              <div className="cc-label" style={{ marginBottom: 4 }}>Create Version v{entry.version + 1} (preserves audit trail of v{entry.version})</div>
                              <textarea className="cc-textarea" style={{ minHeight: 64 }} value={supersedeContent} onChange={(e) => setSupersedeContent(e.target.value)} />
                              <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
                                <button type="button" className="cc-btn cc-btn-sm cc-btn-primary" disabled={busy} onClick={() => void handleSupersedeMemory(entry)}>
                                  Publish v{entry.version + 1}
                                </button>
                                <button type="button" className="cc-btn cc-btn-sm" onClick={() => setSupersedeId(null)}>Cancel</button>
                              </div>
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                  {memSlice.hasMore && (
                    <ListShowMore
                      remaining={memSlice.remaining}
                      total={memSlice.total}
                      onShowMore={() => setMemLimit((n) => n + 15)}
                    />
                  )}
                </>
              )}
            </div>
          </>
        ) : (
          <>
            <div className="kp-view-toolbar">
              <label className="kp-search-field">
                <Search size={14} aria-hidden="true" />
                <input
                  type="search"
                  placeholder="Search documents by title, category, or author..."
                  value={docQuery}
                  onChange={(e) => {
                    setDocQuery(e.target.value);
                    setDocLimit(15);
                  }}
                  aria-label="Search documents"
                />
              </label>
              <FilterChipBar
                label="Filter documents"
                activeId={docCategoryFilter}
                onChange={(id) => {
                  setDocCategoryFilter(id);
                  setDocLimit(15);
                }}
                chips={[
                  { id: 'all', label: 'All', count: documents.length },
                  { id: 'adr', label: 'ADR', count: documents.filter((d) => d.category === 'adr').length },
                  { id: 'runbook', label: 'Runbook', count: documents.filter((d) => d.category === 'runbook').length },
                  { id: 'incident_report', label: 'Incident', count: documents.filter((d) => d.category === 'incident_report').length },
                  { id: 'checklist', label: 'Checklist', count: documents.filter((d) => d.category === 'checklist').length },
                ]}
              />
            </div>

            <div className="cc-grid-main-side">
              <div className="cc-panel">
                <div className="cc-panel-head">
                  <h2 className="cc-panel-title">Documents ({filteredDocs.length})</h2>
                </div>
                {filteredDocs.length === 0 ? (
                  <EmptyStateCard
                    title={documents.length === 0 ? 'No documents authored' : 'No matching documents'}
                    description={
                      documents.length === 0
                        ? 'Create an ADR, runbook, or incident postmortem in Markdown.'
                        : 'Clear the search or category chip to view all documents.'
                    }
                    actionLabel={documents.length === 0 ? 'New Document' : 'Clear filters'}
                    onAction={() => {
                      if (documents.length === 0) {
                        setShowNewDoc(true);
                      } else {
                        setDocQuery('');
                        setDocCategoryFilter('all');
                      }
                    }}
                  />
                ) : (
                  <>
                    <div className="cc-row-list">
                      {docSlice.visible.map((doc) => (
                        <button
                          type="button"
                          className="cc-row-item"
                          key={doc.id}
                          onClick={() => {
                            setSelectedDocId(doc.id);
                            setEditDraft(null);
                          }}
                          style={{
                            width: '100%',
                            border: 'none',
                            textAlign: 'left',
                            cursor: 'pointer',
                            background: activeDoc?.id === doc.id ? 'var(--cc-accent-subtle)' : 'transparent',
                          }}
                        >
                          <div>
                            <div className="cc-row-title">{doc.title}</div>
                            <div className="cc-row-meta">
                              {doc.category.replace('_', ' ')} · Source: {doc.sourceOfTruth} · Updated by {doc.updatedByName}
                            </div>
                          </div>
                        </button>
                      ))}
                    </div>
                    {docSlice.hasMore && (
                      <ListShowMore
                        remaining={docSlice.remaining}
                        total={docSlice.total}
                        onShowMore={() => setDocLimit((n) => n + 15)}
                      />
                    )}
                  </>
                )}
              </div>

              <div className="cc-panel">
                <div className="cc-panel-head">
                  <div>
                    <h2 className="cc-panel-title">{activeDoc ? activeDoc.title : 'Document Reader'}</h2>
                    {activeDoc && (
                      <span className="cc-panel-sub">
                        {activeDoc.category.replace('_', ' ')} · Official source: {activeDoc.sourceOfTruth}
                      </span>
                    )}
                  </div>
                  {activeDoc && (
                    <div style={{ display: 'flex', gap: 8 }}>
                      {editDraft === null ? (
                        <>
                          <button type="button" className="cc-btn cc-btn-sm" onClick={() => setEditDraft(activeDoc.contentMarkdown)}>
                            Edit Markdown
                          </button>
                          <button type="button" className="cc-btn cc-btn-sm cc-btn-danger" onClick={() => ask(removal('Delete', activeDoc.title, 'Its text is deleted from Kepler, and Kepler has no other copy of it.'), () => void handleDeleteDoc(activeDoc))}>
                            <Trash2 size={12} aria-hidden="true" /> Delete
                          </button>
                        </>
                      ) : (
                        <>
                          <button type="button" className="cc-btn cc-btn-sm cc-btn-primary" onClick={() => void handleSaveDoc(activeDoc)}>
                            <Save size={12} aria-hidden="true" /> Save
                          </button>
                          <button type="button" className="cc-btn cc-btn-sm" onClick={() => setEditDraft(null)}>
                            Cancel
                          </button>
                        </>
                      )}
                    </div>
                  )}
                </div>
                <div className="cc-panel-body">
                  {activeDoc ? (
                    editDraft !== null ? (
                      <div className="cc-grid-2">
                        <textarea
                          className="cc-textarea cc-mono"
                          style={{ minHeight: 340 }}
                          value={editDraft}
                          onChange={(e) => setEditDraft(e.target.value)}
                        />
                        <div style={{ border: '1px solid var(--cc-border)', borderRadius: 'var(--cc-radius-sm)', padding: 12 }}>
                          <MarkdownView markdown={editDraft} />
                        </div>
                      </div>
                    ) : (
                      <MarkdownView markdown={activeDoc.contentMarkdown} />
                    )
                  ) : (
                    <EmptyStateCard
                      title="No document selected"
                      description="Select a document from the list to read or edit its Markdown content."
                    />
                  )}
                </div>
              </div>
            </div>
          </>
        )}
        {question}
      </div>
    );
  }

  // Team, Integrations & Governance View
  async function handleSaveIntegration(item: IntegrationPublic): Promise<void> {
    const draft = intEdits[item.id] ?? { endpointUrl: item.endpointUrl ?? '', secret: '' };
    try {
      await api.configureIntegration(item.id, {
        endpointUrl: draft.endpointUrl,
        secret: draft.secret || undefined,
      });
      setIntEdits((prev) => ({ ...prev, [item.id]: { endpointUrl: draft.endpointUrl, secret: '' } }));
      await onRefresh();
      onToast(`Updated ${item.name} (secret encrypted server-side)`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to configure integration');
    }
  }

  async function handleTestIntegration(id: IntegrationId): Promise<void> {
    setTestingInt(id);
    try {
      const res = await api.testIntegration(id);
      await onRefresh();
      onToast(res.ok ? `${res.integration.name} connected (${res.integration.lastLatencyMs}ms)` : `${res.integration.name}: ${res.integration.lastError}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Health check failed');
    } finally {
      setTestingInt(null);
    }
  }

  async function handleDisconnectIntegration(id: IntegrationId): Promise<void> {
    try {
      await api.disconnectIntegration(id);
      await onRefresh();
      onToast('Integration disconnected and secret purged');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Disconnect failed');
    }
  }

  async function handleAddMember(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      await api.addMember({ name: memName, email: memEmail, password: memPass, role: memRole });
      setMemName('');
      setMemEmail('');
      setMemPass('');
      setShowAddMemberSheet(false);
      await onRefresh();
      onToast('Team member added');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to add member');
    } finally {
      setBusy(false);
    }
  }

  async function handleRoleChange(id: string, role: Role): Promise<void> {
    try {
      await api.updateMember(id, { role });
      await onRefresh();
      onToast(`Role updated to ${role}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Role update denied');
    }
  }

  async function handleCreateBudget(e: FormEvent): Promise<void> {
    e.preventDefault();
    try {
      await api.createBudget({
        ...(bdgScope ? { scope: 'project', scopeId: bdgScope } : { scope: 'organization' }),
        scopeName: projects.find((project) => project.id === bdgScope)?.name ?? 'Everything',
        monthlyLimitUsd: Number(bdgLimit),
      });
      setShowAddBudgetSheet(false);
      await onRefresh();
      onToast('Spending limit added');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create budget');
    }
  }

  async function handleDeletePolicy(id: string): Promise<void> {
    try {
      await api.deletePolicy(id);
      await onRefresh();
      onToast('Governance policy deleted');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete policy');
    }
  }

  async function handleDeleteBudget(id: string): Promise<void> {
    try {
      await api.deleteBudget(id);
      await onRefresh();
      onToast('Spending limit deleted');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete budget');
    }
  }

  async function handleVerifyAuditChain(): Promise<void> {
    try {
      const res = await api.verifyAuditChain();
      setAuditVerify(res);
      onToast(res.valid ? `Audit hash chain verified (${res.totalEvents} events)` : `Tampering detected at ${res.brokenAtId}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Audit verification failed');
    }
  }

  async function handleCreateModelRoute(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      await api.createModelRoute({
        name: rtName,
        provider: rtProvider,
        modelId: rtModelId,
        complexity: rtComplexity,
        costTier: rtCostTier,
        latencyTier: rtLatencyTier,
        configured: rtConfigured,
        fallbackRouteId: rtFallbackId || undefined,
      });
      setRtName('');
      setRtModelId('');
      setRtFallbackId('');
      setShowAddRouteSheet(false);
      await onRefresh();
      onToast('Model route added to router registry');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create model route');
    } finally {
      setBusy(false);
    }
  }

  async function handleToggleRoute(route: ModelRoute): Promise<void> {
    try {
      await api.updateModelRoute(route.id, { enabled: !route.enabled });
      await onRefresh();
      onToast(`Route "${route.name}" ${!route.enabled ? 'enabled' : 'disabled'}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update route');
    }
  }

  async function handleDeleteRoute(id: string): Promise<void> {
    try {
      await api.deleteModelRoute(id);
      await onRefresh();
      onToast('Model route removed');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete route');
    }
  }

  async function handleTestRouterResolve(): Promise<void> {
    try {
      const res = await api.resolveModelRoute({ complexity: 'high', requireTools: true });
      setRtResolution(res);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Route preview failed');
    }
  }

  const govTabLabels: Record<'integrations' | 'team' | 'router' | 'policies' | 'audit', string> = {
    integrations: 'Integrations',
    team: `People (${members.length})`,
    router: `Model Router (${modelRoutes.length})`,
    policies: 'Spending and policies',
    audit: `Audit log (${auditLogs.length})`,
  };

  return (
    <div className={hideHeader ? 'cc-stack-md' : 'kp-view-page'}>
      {!hideHeader ? (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Team, Integrations, Model Router &amp; Governance</h1>
            <p className="kp-view-subtitle">
              Server-side secret vault (AES-256-GCM), RBAC access control, configurable Model Router, policies, budgets, and immutable audit log.
            </p>
          </div>
          {!hideGovTabs && (
            <div className="kp-view-actions">
              <div className="cc-tabs">
                {visibleGovTabs.map((tabId) => (
                  <button key={tabId} type="button" className={`cc-tab ${govTab === tabId ? 'active' : ''}`} onClick={() => setGovTab(tabId)}>
                    {govTabLabels[tabId]}
                  </button>
                ))}
              </div>
            </div>
          )}
        </header>
      ) : !hideGovTabs ? (
        <div className="kp-gov-tabs">
          <div className="cc-tabs">
            {visibleGovTabs.map((tabId) => (
              <button key={tabId} type="button" className={`cc-tab ${govTab === tabId ? 'active' : ''}`} onClick={() => setGovTab(tabId)}>
                {govTabLabels[tabId]}
              </button>
            ))}
          </div>
        </div>
      ) : null}

      <SideSheet
        open={showAddMemberSheet}
        title="Add Team Member"
        subtitle="Create a local workspace account with explicit RBAC role assignment."
        onClose={() => setShowAddMemberSheet(false)}
      >
        <form onSubmit={handleAddMember} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <label className="cc-field">
            <span className="cc-label">Full Name</span>
            <input className="cc-input" value={memName} onChange={(e) => setMemName(e.target.value)} required />
          </label>
          <label className="cc-field">
            <span className="cc-label">Work Email</span>
            <input type="email" className="cc-input" value={memEmail} onChange={(e) => setMemEmail(e.target.value)} required />
          </label>
          <label className="cc-field">
            <span className="cc-label">Initial Password (min. 10 chars)</span>
            <input type="password" className="cc-input" minLength={10} value={memPass} onChange={(e) => setMemPass(e.target.value)} required />
          </label>
          <label className="cc-field">
            <span className="cc-label">RBAC Role</span>
            <select className="cc-select" value={memRole} onChange={(e) => setMemRole(e.target.value as Role)}>
              {ROLES.map((r) => (
                <option key={r} value={r}>{r}</option>
              ))}
            </select>
          </label>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Create Member</button>
            <button type="button" className="cc-btn" onClick={() => setShowAddMemberSheet(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      <SideSheet
        open={showAddRouteSheet}
        title="Register Model Route"
        subtitle="Add an enabled model endpoint with cost, latency, and fallback rules."
        onClose={() => setShowAddRouteSheet(false)}
      >
        <form onSubmit={handleCreateModelRoute} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <label className="cc-field">
            <span className="cc-label">Route Name</span>
            <input className="cc-input" placeholder="Primary Architecture & Security Route" value={rtName} onChange={(e) => setRtName(e.target.value)} required />
          </label>
          <div className="cc-grid-2">
            <label className="cc-field">
              <span className="cc-label">Provider</span>
              <select className="cc-select" value={rtProvider} onChange={(e) => setRtProvider(e.target.value as ModelRouteProvider)}>
                <option value="openhands">OpenHands Runtime</option>
                <option value="eros">EROS Control Plane</option>
                <option value="mcp">MCP Tool Server</option>
                <option value="openai_compatible">OpenAI-Compatible BFF</option>
                <option value="anthropic_compatible">Anthropic-Compatible BFF</option>
                <option value="gemini_compatible">Gemini-Compatible BFF</option>
              </select>
            </label>
            <label className="cc-field">
              <span className="cc-label">Model Identifier</span>
              <input className="cc-input cc-mono" placeholder="provider-configured-model-id" value={rtModelId} onChange={(e) => setRtModelId(e.target.value)} required />
            </label>
          </div>
          <div className="cc-grid-2">
            <label className="cc-field">
              <span className="cc-label">Complexity</span>
              <select className="cc-select" value={rtComplexity} onChange={(e) => setRtComplexity(e.target.value as 'any' | 'low' | 'medium' | 'high')}>
                <option value="any">Any</option>
                <option value="low">Low</option>
                <option value="medium">Medium</option>
                <option value="high">High</option>
              </select>
            </label>
            <label className="cc-field">
              <span className="cc-label">Cost / Latency</span>
              <div style={{ display: 'flex', gap: 8 }}>
                <select className="cc-select" value={rtCostTier} onChange={(e) => setRtCostTier(e.target.value as 'low' | 'medium' | 'high')}>
                  <option value="low">Low $</option>
                  <option value="medium">Med $$</option>
                  <option value="high">High $$$</option>
                </select>
                <select className="cc-select" value={rtLatencyTier} onChange={(e) => setRtLatencyTier(e.target.value as 'fast' | 'balanced' | 'deep')}>
                  <option value="fast">Fast</option>
                  <option value="balanced">Balanced</option>
                  <option value="deep">Deep</option>
                </select>
              </div>
            </label>
          </div>
          <label className="cc-field">
            <span className="cc-label">Fallback Route (optional)</span>
            <select className="cc-select" value={rtFallbackId} onChange={(e) => setRtFallbackId(e.target.value)}>
              <option value="">None</option>
              {modelRoutes.map((r) => <option key={r.id} value={r.id}>{r.name} ({r.modelId})</option>)}
            </select>
          </label>
          <label style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontSize: 'var(--cc-fs-xs)', minHeight: 'var(--cc-touch-min)', cursor: 'pointer' }}>
            <input type="checkbox" checked={rtConfigured} onChange={(e) => setRtConfigured(e.target.checked)} />
            Provider credentials are configured in backend runtime
          </label>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Add Model Route</button>
            <button type="button" className="cc-btn" onClick={() => setShowAddRouteSheet(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      <SideSheet
        open={showAddBudgetSheet}
        title="Add a spending limit"
        subtitle="Once the orders of the month reach it, no other order starts. Orders already running finish."
        onClose={() => setShowAddBudgetSheet(false)}
      >
        <form onSubmit={handleCreateBudget} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="cc-grid-2">
            <label className="cc-field">
              <span className="cc-label">For</span>
              <select className="cc-select" value={bdgScope} onChange={(e) => setBdgScope(e.target.value)}>
                <option value="">Everything</option>
                {projects.map((project) => (
                  <option key={project.id} value={project.id}>{project.name}</option>
                ))}
              </select>
            </label>
            <label className="cc-field">
              <span className="cc-label">Most in a month (USD)</span>
              <input type="number" min="1" className="cc-input cc-mono" value={bdgLimit} onChange={(e) => setBdgLimit(e.target.value)} required />
            </label>
          </div>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Add the limit</button>
            <button type="button" className="cc-btn" onClick={() => setShowAddBudgetSheet(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      {govTab === 'integrations' && (
        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(min(340px, 100%), 1fr))', gap: 16 }}>
          {integrations.map((item) => {
            const draft = intEdits[item.id] ?? { endpointUrl: item.endpointUrl ?? '', secret: '' };
            const isNotImpl = item.status === 'not_implemented';
            return (
              <div className="cc-panel" key={item.id}>
                <div className="cc-panel-head">
                  <div>
                    <h2 className="cc-panel-title">{item.name}</h2>
                    <span className="cc-panel-sub">Tier {item.tier} · Secret: {item.secretSource}</span>
                  </div>
                  <StepStateBadge status={item.status} />
                </div>
                <div className="cc-panel-body">
                  <p style={{ margin: '0 0 12px', fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-2)' }}>{item.description}</p>
                  {item.lastError && <div className="cc-alert error">{item.lastError}</div>}
                  {item.discoveredTools && item.discoveredTools.length > 0 && (
                    <div className="cc-row-meta" style={{ marginBottom: 12 }}>
                      Discovered MCP tools: <span className="cc-mono">{item.discoveredTools.join(', ')}</span>
                    </div>
                  )}
                  {!isNotImpl && (
                    <>
                      {item.id !== 'github' && (
                        <label className="cc-field">
                          <span className="cc-label">Endpoint URL (HTTPS; SSRF-checked)</span>
                          <input
                            className="cc-input cc-mono"
                            placeholder="https://..."
                            value={draft.endpointUrl}
                            onChange={(e) => setIntEdits((p) => ({ ...p, [item.id]: { ...draft, endpointUrl: e.target.value } }))}
                          />
                        </label>
                      )}
                      <div className="cc-field">
                        <label className="cc-label">
                          API Token / Secret ({item.hasSecret ? 'stored server-side, enter new value to rotate' : 'optional'})
                        </label>
                        <input
                          type="password"
                          className="cc-input"
                          placeholder={item.hasSecret ? '•••••••• (encrypted in server vault)' : 'Paste token'}
                          value={draft.secret}
                          onChange={(e) => setIntEdits((p) => ({ ...p, [item.id]: { ...draft, secret: e.target.value } }))}
                        />
                      </div>
                      <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                        <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => void handleSaveIntegration(item)}>
                          Save Config
                        </button>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          onClick={() => void handleTestIntegration(item.id)}
                          disabled={testingInt === item.id}
                        >
                          <RefreshCw size={12} /> {testingInt === item.id ? 'Testing...' : 'Health Check'}
                        </button>
                        {item.hasSecret && (
                          <button type="button" className="cc-btn cc-btn-sm cc-btn-ghost" onClick={() => ask(integrationRemoval(item), () => void handleDisconnectIntegration(item.id))}>
                            <Unplug size={12} /> Disconnect
                          </button>
                        )}
                      </div>
                    </>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {govTab === 'team' && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
          <Surface
            title={`People (${members.length})`}
            side={
              <button type="button" className="cc-btn cc-btn-sm" onClick={() => setShowAddMemberSheet(true)}>
                <Plus size={13} aria-hidden="true" /> Add a person
              </button>
            }
          >
            <ul className="kp-sf-rows">
              {members.map((m) => (
                <SurfaceRow key={m.id} title={m.name} note={`${m.email} · last here ${m.lastLoginAt ? formatRelativeTime(m.lastLoginAt) : 'never'}`}>
                  <StatePill state={m.status === 'active' ? 'ok' : 'off'}>{m.status}</StatePill>
                  <select
                    className="cc-select kp-sf-pick"
                    value={m.role}
                    disabled={m.id === currentUser.id}
                    onChange={(e) => void handleRoleChange(m.id, e.target.value as Role)}
                    aria-label={`Role for ${m.name}`}
                  >
                    {ROLES.map((r) => (
                      <option key={r} value={r}>{r}</option>
                    ))}
                  </select>
                </SurfaceRow>
              ))}
            </ul>
          </Surface>

          <Surface title="Invite someone" note="The code works once, for 72 hours, on the sign in page. You see it only once.">
            <form className="kp-sf-line kp-sf-foot" onSubmit={(e) => void handleCreateInvite(e)}>
              <input
                type="email"
                className="cc-input"
                aria-label="Email of the person to invite"
                placeholder="teammate@company.com"
                value={inviteEmail}
                onChange={(e) => setInviteEmail(e.target.value)}
                required
              />
              <select className="cc-select" aria-label="Role of the person to invite" value={inviteRole} onChange={(e) => setInviteRole(e.target.value as Role)}>
                {ROLES.map((r) => (
                  <option key={r} value={r}>{r}</option>
                ))}
              </select>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || !inviteEmail.trim()}>
                <MailPlus size={13} aria-hidden="true" /> Create the code
              </button>
            </form>
            {createdInviteToken && (
              <div className="kp-sf-line kp-sf-foot" role="status">
                <code className="cc-mono" style={{ flex: 1, minWidth: 0, wordBreak: 'break-all' }}>{createdInviteToken}</code>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  onClick={() => {
                    void navigator.clipboard?.writeText(createdInviteToken);
                    onToast('Invite code copied');
                  }}
                >
                  <Copy size={13} aria-hidden="true" /> Copy
                </button>
              </div>
            )}
            {invites.length > 0 && (
              <ul className="kp-sf-rows">
                {invites.map((inv) => (
                  <SurfaceRow key={inv.id} title={inv.email} note={`${inv.role} · until ${new Date(inv.expiresAt).toLocaleString()}`}>
                    <StatePill state={inv.status === 'accepted' ? 'ok' : inv.status === 'pending' ? 'plain' : 'bad'}>{inv.status}</StatePill>
                    <button type="button" className="cc-btn cc-btn-sm" disabled={busy} aria-label={`Revoke invite for ${inv.email}`} onClick={() => ask(removal('Revoke', `the invite for ${inv.email}`, 'The link they were given stops working.'), () => void handleRevokeInvite(inv))}>
                      Revoke
                    </button>
                  </SurfaceRow>
                ))}
              </ul>
            )}
          </Surface>
        </div>
      )}

      {govTab === 'router' && (
        <div className="cc-stack-md">
          {rtResolution && (
            <div className={`cc-alert ${rtResolution.selected ? 'ok' : 'warn'}`} role="status">
              {rtResolution.reason}
              {rtResolution.fallbackChain.length > 0 ? ` Then: ${rtResolution.fallbackChain.map((f) => f.name).join(', ')}` : ''}
            </div>
          )}
          <ChatModelNow />
          <ModelRoutesPanel
            routes={modelRoutes}
            onAdd={() => setShowAddRouteSheet(true)}
            onTest={() => void handleTestRouterResolve()}
            onToggle={(route) => void handleToggleRoute(route)}
            onDelete={(id) => ask(removal('Delete', modelRoutes.find((route) => route.id === id)?.name ?? 'this model', 'Its settings are deleted, and no order can be sent to it.'), () => void handleDeleteRoute(id))}
          />
        </div>
      )}

      {govTab === 'policies' && (
        <div className="kp-settings-shell">
          <Surface
            title={`Spending limits (${budgets.length})`}
            note="What the orders can cost in a month, as the coding tools report it"
            side={
              <button type="button" className="cc-btn cc-btn-sm" onClick={() => setShowAddBudgetSheet(true)}>
                <Plus size={13} aria-hidden="true" /> Add a limit
              </button>
            }
          >
            <ul className="kp-sf-rows">
              {budgets.map((b) => (
                <SurfaceRow key={b.id} title={b.scopeName} note={b.status === 'exceeded' ? 'Reached: no other order starts this month' : `${b.scope === 'project' ? 'This project' : 'Every project'} · warns at ${b.alertThresholdPct}%`}>
                  <span className="cc-num">
                    ${b.spentUsd.toFixed(2)} of ${b.monthlyLimitUsd.toFixed(2)}
                  </span>
                  <button type="button" className="cc-btn cc-btn-sm" title="Delete limit" aria-label={`Delete limit ${b.scopeName}`} onClick={() => ask(removal('Delete', `the limit of ${b.scopeName}`, `Orders no longer stop when they reach $${b.monthlyLimitUsd.toFixed(2)} in a month.`), () => void handleDeleteBudget(b.id))}>
                    <Trash2 size={13} aria-hidden="true" />
                  </button>
                </SurfaceRow>
              ))}
            </ul>
          </Surface>

          <Surface title={`Policies (${policies.length})`} note="What stops and waits for a person">
            <ul className="kp-sf-rows">
              {policies.map((p) => (
                <SurfaceRow key={p.id} title={p.name} note={`${p.description} · asks for: ${p.requireApprovalFor.join(', ') || 'nothing'}`}>
                  <StatePill state={p.enforcement === 'enforce' ? 'ok' : 'off'}>{p.enforcement}</StatePill>
                  <button type="button" className="cc-btn cc-btn-sm" title="Delete policy" aria-label={`Delete policy ${p.name}`} onClick={() => ask(removal('Delete', p.name, `It no longer makes work wait for a person: ${p.requireApprovalFor.join(', ') || 'nothing'}.`), () => void handleDeletePolicy(p.id))}>
                    <Trash2 size={13} aria-hidden="true" />
                  </button>
                </SurfaceRow>
              ))}
            </ul>
          </Surface>
        </div>
      )}

      {govTab === 'audit' && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          {auditLogs.length > 0 && <div className="kp-view-toolbar">
            <label className="kp-search-field">
              <Search size={14} aria-hidden="true" />
              <input
                type="search"
                placeholder="Search by person, action or detail"
                value={auditQuery}
                onChange={(e) => {
                  setAuditQuery(e.target.value);
                  setAuditLimit(20);
                }}
                aria-label="Search audit log"
              />
            </label>
            <FilterChipBar
              label="Filter audit events"
              activeId={auditOutcomeFilter}
              onChange={(id) => {
                setAuditOutcomeFilter(id);
                setAuditLimit(20);
              }}
              chips={[
                { id: 'all', label: 'All', count: auditLogs.length },
                { id: 'success', label: 'Success', count: auditLogs.filter((e) => e.outcome === 'success').length },
                { id: 'denied', label: 'Denied', count: auditLogs.filter((e) => e.outcome !== 'success').length },
              ]}
            />
          </div>}

          <Surface
            title={`Audit log (${filteredAuditLogs.length})`}
            note="Every action, in a chain of hashes that shows if a line was changed. Secrets are hidden."
            side={
              <div className="kp-sf-line">
                <button type="button" className="cc-btn cc-btn-sm" disabled={busy} onClick={() => void handleExportBackup()}>
                  <Download size={13} aria-hidden="true" /> Export
                </button>
                <button type="button" className="cc-btn cc-btn-sm" onClick={() => void handleVerifyAuditChain()}>
                  <CheckCircle2 size={13} aria-hidden="true" /> Verify the chain
                </button>
              </div>
            }
          >
            {auditVerify && (
              <div className="cc-panel-body" style={{ paddingBottom: 0 }}>
                <div className={`cc-alert ${auditVerify.valid ? 'ok' : 'error'}`}>
                  {auditVerify.valid
                    ? `Integrity verified: all ${auditVerify.totalEvents} audit event hashes match the SHA-256 chain.`
                    : `Integrity check FAILED at event ${auditVerify.brokenAtId ?? 'unknown'} (${auditVerify.totalEvents} total events).`}
                </div>
              </div>
            )}
            {filteredAuditLogs.length === 0 ? (
              auditLogs.length === 0 ? (
                <p className="kp-sf-none">Nothing recorded, or your role cannot read the log.</p>
              ) : (
                <EmptyStateCard
                  title="Nothing matches"
                  description="Clear the search or the filter to see every line."
                  actionLabel="Clear filters"
                  onAction={() => {
                    setAuditQuery('');
                    setAuditOutcomeFilter('all');
                  }}
                />
              )
            ) : (
              <>
                <ul className="kp-sf-rows">
                  {auditSlice.visible.map((ev) => (
                    <SurfaceRow key={ev.id} title={ev.action} note={`${new Date(ev.timestamp).toLocaleString()} · ${ev.actorEmail} (${ev.actorRole}) · ${ev.details}`}>
                      <StatePill state={ev.outcome === 'success' ? 'ok' : 'bad'}>{ev.outcome}</StatePill>
                    </SurfaceRow>
                  ))}
                </ul>
                {auditSlice.hasMore && (
                  <ListShowMore
                    remaining={auditSlice.remaining}
                    total={auditSlice.total}
                    onShowMore={() => setAuditLimit((n) => n + 20)}
                  />
                )}
              </>
            )}
          </Surface>
        </div>
      )}
      {question}
    </div>
  );
}
