import { useEffect, useMemo, useState, type FormEvent, type ReactElement } from 'react';
import { CheckCircle2, Copy, Download, MailPlus, Plus, RefreshCw, Save, Search, Shield, Trash2, Unplug } from 'lucide-react';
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
import { api } from '../apiClient';
import { ModelRoutesPanel } from './ModelRoutesPanel';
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
  const [bdgScope, setBdgScope] = useState<'organization' | 'project' | 'agent'>('organization');
  const [bdgName, setBdgName] = useState('');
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
            <div className="cc-field">
              <label className="cc-label">Memory Title</label>
              <input className="cc-input" placeholder="ADR: All production rollouts require V04 Security Gate" value={memTitle} onChange={(e) => setMemTitle(e.target.value)} required />
            </div>
            <div className="cc-grid-2">
              <div className="cc-field">
                <label className="cc-label">Memory Type</label>
                <select className="cc-select" value={memType} onChange={(e) => setMemType(e.target.value as MemoryType)}>
                  {MEMORY_TYPES.map((t) => (
                    <option key={t} value={t}>{t.replace('_', ' ')}</option>
                  ))}
                </select>
              </div>
              <div className="cc-field">
                <label className="cc-label">Decision Status</label>
                <select className="cc-select" value={memStatus} onChange={(e) => setMemStatus(e.target.value as MemoryStatus)}>
                  <option value="active">Active Knowledge</option>
                  <option value="approved_decision">Approved Decision (immutable, supersede only)</option>
                </select>
              </div>
            </div>
            <div className="cc-field">
              <label className="cc-label">Project Scope (isolated per project)</label>
              <select className="cc-select" value={memProjectId} onChange={(e) => setMemProjectId(e.target.value)}>
                <option value="">Organization-wide</option>
                {projects.map((p) => <option key={p.id} value={p.id}>{p.key}: {p.name}</option>)}
              </select>
            </div>
            <div className="cc-grid-2">
              <div className="cc-field">
                <label className="cc-label">Vertical</label>
                <select className="cc-select" value={memVerticalId} onChange={(e) => setMemVerticalId(e.target.value)}>
                  <option value="">No specific vertical</option>
                  {verticals.map((v) => <option key={v.id} value={v.id}>{v.code} {v.name}</option>)}
                </select>
              </div>
              <div className="cc-field">
                <label className="cc-label">Source Provenance</label>
                <input className="cc-input" placeholder="e.g. ADR-012 / PR #44" value={memSource} onChange={(e) => setMemSource(e.target.value)} />
              </div>
            </div>
            <div className="cc-field">
              <label className="cc-label">Content (secrets are automatically redacted server-side)</label>
              <textarea className="cc-textarea" style={{ minHeight: 110 }} value={memContent} onChange={(e) => setMemContent(e.target.value)} required />
            </div>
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
            <div className="cc-field">
              <label className="cc-label">Document Title</label>
              <input className="cc-input" placeholder="ADR-014: Control Plane Cutover" value={docTitle} onChange={(e) => setDocTitle(e.target.value)} required />
            </div>
            <div className="cc-grid-2">
              <div className="cc-field">
                <label className="cc-label">Category</label>
                <select className="cc-select" value={docCategory} onChange={(e) => setDocCategory(e.target.value as DocumentCategory)}>
                  <option value="adr">ADR</option>
                  <option value="runbook">Runbook</option>
                  <option value="incident_report">Incident Report</option>
                  <option value="deployment_notes">Deployment Notes</option>
                  <option value="checklist">Operational Checklist</option>
                </select>
              </div>
              <div className="cc-field">
                <label className="cc-label">Official Source of Truth</label>
                <select className="cc-select" value={docSource} onChange={(e) => setDocSource(e.target.value as DocumentSourceOfTruth)}>
                  <option value="repository">Git Repository</option>
                  <option value="eros">EROS Control Plane</option>
                  <option value="local">Local Workspace</option>
                </select>
              </div>
            </div>
            <div className="cc-grid-2">
              <div className="cc-field">
                <label className="cc-label">Project (optional)</label>
                <select className="cc-select" value={docProjectId} onChange={(e) => setDocProjectId(e.target.value)}>
                  <option value="">No project</option>
                  {projects.map((p) => <option key={p.id} value={p.id}>{p.key}</option>)}
                </select>
              </div>
              <div className="cc-field">
                <label className="cc-label">Repository (optional)</label>
                <select className="cc-select" value={docRepoId} onChange={(e) => setDocRepoId(e.target.value)}>
                  <option value="">No repo</option>
                  {repositories.map((r) => <option key={r.id} value={r.id}>{r.fullName}</option>)}
                </select>
              </div>
            </div>
            <div className="cc-field">
              <label className="cc-label">Canonical Source URL (optional)</label>
              <input className="cc-input" placeholder="https://github.com/org/repo/blob/main/docs/adr-014.md" value={docSourceUrl} onChange={(e) => setDocSourceUrl(e.target.value)} />
            </div>
            <div className="cc-field">
              <label className="cc-label">Markdown Content</label>
              <textarea className="cc-textarea cc-mono" style={{ minHeight: 160 }} value={docContent} onChange={(e) => setDocContent(e.target.value)} />
            </div>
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
                        <div className="cc-row-item" key={entry.id} style={{ flexDirection: 'column', gap: 6 }}>
                          <div style={{ width: '100%', display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: 10, flexWrap: 'wrap' }}>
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
                          <div style={{ fontSize: 12, color: 'var(--cc-text-2)', whiteSpace: 'pre-wrap' }}>{entry.content}</div>
                          {supersedeId === entry.id && (
                            <div style={{ width: '100%', marginTop: 6, padding: 10, border: '1px solid var(--cc-border)', borderRadius: 6, background: 'var(--cc-surface-2)' }}>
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
                    <div style={{ display: 'flex', gap: 6 }}>
                      {editDraft === null ? (
                        <>
                          <button type="button" className="cc-btn cc-btn-sm" onClick={() => setEditDraft(activeDoc.contentMarkdown)}>
                            Edit Markdown
                          </button>
                          <button type="button" className="cc-btn cc-btn-sm cc-btn-danger" onClick={() => void handleDeleteDoc(activeDoc)}>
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
                        <div style={{ border: '1px solid var(--cc-border)', borderRadius: 6, padding: 12 }}>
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
      await api.createBudget({ scope: bdgScope, scopeName: bdgName, monthlyLimitUsd: Number(bdgLimit) });
      setBdgName('');
      setShowAddBudgetSheet(false);
      await onRefresh();
      onToast('Budget limit configured');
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
      onToast('Budget limit deleted');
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
    team: `Team & RBAC (${members.length})`,
    router: `Model Router (${modelRoutes.length})`,
    policies: 'Policies & Budgets',
    audit: `Audit Log (${auditLogs.length})`,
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
        <div style={{ display: 'flex', justifyContent: 'flex-start', flexWrap: 'wrap' }}>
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
          <div className="cc-field">
            <label className="cc-label">Full Name</label>
            <input className="cc-input" value={memName} onChange={(e) => setMemName(e.target.value)} required />
          </div>
          <div className="cc-field">
            <label className="cc-label">Work Email</label>
            <input type="email" className="cc-input" value={memEmail} onChange={(e) => setMemEmail(e.target.value)} required />
          </div>
          <div className="cc-field">
            <label className="cc-label">Initial Password (min. 10 chars)</label>
            <input type="password" className="cc-input" minLength={10} value={memPass} onChange={(e) => setMemPass(e.target.value)} required />
          </div>
          <div className="cc-field">
            <label className="cc-label">RBAC Role</label>
            <select className="cc-select" value={memRole} onChange={(e) => setMemRole(e.target.value as Role)}>
              {ROLES.map((r) => (
                <option key={r} value={r}>{r}</option>
              ))}
            </select>
          </div>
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
          <div className="cc-field">
            <label className="cc-label">Route Name</label>
            <input className="cc-input" placeholder="Primary Architecture & Security Route" value={rtName} onChange={(e) => setRtName(e.target.value)} required />
          </div>
          <div className="cc-grid-2">
            <div className="cc-field">
              <label className="cc-label">Provider</label>
              <select className="cc-select" value={rtProvider} onChange={(e) => setRtProvider(e.target.value as ModelRouteProvider)}>
                <option value="openhands">OpenHands Runtime</option>
                <option value="eros">EROS Control Plane</option>
                <option value="mcp">MCP Tool Server</option>
                <option value="openai_compatible">OpenAI-Compatible BFF</option>
                <option value="anthropic_compatible">Anthropic-Compatible BFF</option>
                <option value="gemini_compatible">Gemini-Compatible BFF</option>
              </select>
            </div>
            <div className="cc-field">
              <label className="cc-label">Model Identifier</label>
              <input className="cc-input cc-mono" placeholder="provider-configured-model-id" value={rtModelId} onChange={(e) => setRtModelId(e.target.value)} required />
            </div>
          </div>
          <div className="cc-grid-2">
            <div className="cc-field">
              <label className="cc-label">Complexity</label>
              <select className="cc-select" value={rtComplexity} onChange={(e) => setRtComplexity(e.target.value as 'any' | 'low' | 'medium' | 'high')}>
                <option value="any">Any</option>
                <option value="low">Low</option>
                <option value="medium">Medium</option>
                <option value="high">High</option>
              </select>
            </div>
            <div className="cc-field">
              <label className="cc-label">Cost / Latency</label>
              <div style={{ display: 'flex', gap: 6 }}>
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
            </div>
          </div>
          <div className="cc-field">
            <label className="cc-label">Fallback Route (optional)</label>
            <select className="cc-select" value={rtFallbackId} onChange={(e) => setRtFallbackId(e.target.value)}>
              <option value="">None</option>
              {modelRoutes.map((r) => <option key={r.id} value={r.id}>{r.name} ({r.modelId})</option>)}
            </select>
          </div>
          <label style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontSize: 12, minHeight: 'var(--cc-touch-min)', cursor: 'pointer' }}>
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
        title="Add Budget Limit"
        subtitle="Configure a monthly spend cap with automated warning thresholds."
        onClose={() => setShowAddBudgetSheet(false)}
      >
        <form onSubmit={handleCreateBudget} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="cc-grid-2">
            <div className="cc-field">
              <label className="cc-label">Scope</label>
              <select className="cc-select" value={bdgScope} onChange={(e) => setBdgScope(e.target.value as 'organization' | 'project' | 'agent')}>
                <option value="organization">Organization</option>
                <option value="project">Project</option>
                <option value="agent">Agent</option>
              </select>
            </div>
            <div className="cc-field">
              <label className="cc-label">Monthly Limit (USD)</label>
              <input type="number" min="1" className="cc-input cc-mono" value={bdgLimit} onChange={(e) => setBdgLimit(e.target.value)} required />
            </div>
          </div>
          <div className="cc-field">
            <label className="cc-label">Budget Name</label>
            <input className="cc-input" placeholder="OpenHands Monthly Compute" value={bdgName} onChange={(e) => setBdgName(e.target.value)} required />
          </div>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Add Budget Limit</button>
            <button type="button" className="cc-btn" onClick={() => setShowAddBudgetSheet(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      {govTab === 'integrations' && (
        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(min(340px, 100%), 1fr))', gap: 14 }}>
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
                  <p style={{ margin: '0 0 10px', fontSize: 12, color: 'var(--cc-text-2)' }}>{item.description}</p>
                  {item.lastError && <div className="cc-alert error">{item.lastError}</div>}
                  {item.discoveredTools && item.discoveredTools.length > 0 && (
                    <div className="cc-row-meta" style={{ marginBottom: 10 }}>
                      Discovered MCP tools: <span className="cc-mono">{item.discoveredTools.join(', ')}</span>
                    </div>
                  )}
                  {!isNotImpl && (
                    <>
                      {item.id !== 'github' && (
                        <div className="cc-field">
                          <label className="cc-label">Endpoint URL (HTTPS; SSRF-checked)</label>
                          <input
                            className="cc-input cc-mono"
                            placeholder="https://..."
                            value={draft.endpointUrl}
                            onChange={(e) => setIntEdits((p) => ({ ...p, [item.id]: { ...draft, endpointUrl: e.target.value } }))}
                          />
                        </div>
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
                          <button type="button" className="cc-btn cc-btn-sm cc-btn-ghost" onClick={() => void handleDisconnectIntegration(item.id)}>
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
        <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div className="cc-panel">
            <div className="cc-panel-head">
              <h2 className="cc-panel-title">Workspace Members ({members.length})</h2>
              <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowAddMemberSheet(true)}>
                <Shield size={13} aria-hidden="true" /> Add Team Member
              </button>
            </div>
            <div className="kp-table-wrap">
              <table className="cc-table">
                <thead>
                  <tr>
                    <th>Member</th>
                    <th>Role (RBAC)</th>
                    <th>Status</th>
                    <th>Last Login</th>
                  </tr>
                </thead>
                <tbody>
                  {members.map((m) => (
                    <tr key={m.id}>
                      <td data-label="Member">
                        <div style={{ fontWeight: 500 }}>{m.name}</div>
                        <div className="cc-row-meta">{m.email}</div>
                      </td>
                      <td data-label="Role (RBAC)">
                        <select
                          className="cc-select"
                          style={{ width: 135, padding: '3px 6px' }}
                          value={m.role}
                          disabled={m.id === currentUser.id}
                          onChange={(e) => void handleRoleChange(m.id, e.target.value as Role)}
                          aria-label={`Role for ${m.name}`}
                        >
                          {ROLES.map((r) => (
                            <option key={r} value={r}>{r}</option>
                          ))}
                        </select>
                      </td>
                      <td data-label="Status">{m.status}</td>
                      <td data-label="Last Login" className="cc-row-meta">{m.lastLoginAt ? new Date(m.lastLoginAt).toLocaleString() : 'Never'}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>

          <div className="cc-panel">
            <div className="cc-panel-head">
              <div>
                <h2 className="cc-panel-title" style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                  <MailPlus size={14} /> Single-Use Team Invites ({invites.length})
                </h2>
                <span className="cc-panel-sub">
                  SHA-256 hashed 72-hour invite tokens redeemed on the Sign-In screen. Tokens are shown once at creation.
                </span>
              </div>
            </div>
            <div className="cc-panel-body" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
              <form
                onSubmit={(e) => void handleCreateInvite(e)}
                style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'flex-end' }}
              >
                <div className="cc-field" style={{ margin: 0, flex: '1 1 220px' }}>
                  <label className="cc-label" htmlFor="cc-invite-email">Invitee Email</label>
                  <input
                    id="cc-invite-email"
                    type="email"
                    className="cc-input"
                    placeholder="teammate@company.com"
                    value={inviteEmail}
                    onChange={(e) => setInviteEmail(e.target.value)}
                    required
                  />
                </div>
                <div className="cc-field" style={{ margin: 0, width: 160 }}>
                  <label className="cc-label" htmlFor="cc-invite-role">RBAC Role</label>
                  <select
                    id="cc-invite-role"
                    className="cc-select"
                    value={inviteRole}
                    onChange={(e) => setInviteRole(e.target.value as Role)}
                  >
                    {ROLES.map((r) => (
                      <option key={r} value={r}>{r}</option>
                    ))}
                  </select>
                </div>
                <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || !inviteEmail.trim()}>
                  <MailPlus size={13} /> Generate Invite Token
                </button>
              </form>

              {createdInviteToken && (
                <div className="cc-alert ok" role="status" style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
                  <div style={{ minWidth: 0 }}>
                    <strong>One-Time Invite Token:</strong>{' '}
                    <code className="cc-mono" style={{ wordBreak: 'break-all' }}>{createdInviteToken}</code>
                  </div>
                  <button
                    type="button"
                    className="cc-btn cc-btn-sm"
                    onClick={() => {
                      void navigator.clipboard?.writeText(createdInviteToken);
                      onToast('Invite token copied to clipboard');
                    }}
                  >
                    <Copy size={11} /> Copy Token
                  </button>
                </div>
              )}

              {invites.length > 0 && (
                <div className="kp-table-wrap">
                  <table className="cc-table">
                    <thead>
                      <tr>
                        <th>Email</th>
                        <th>Role</th>
                        <th>Status</th>
                        <th>Expires</th>
                        <th>Actions</th>
                      </tr>
                    </thead>
                    <tbody>
                      {invites.map((inv) => (
                        <tr key={inv.id}>
                          <td data-label="Email" className="cc-mono">{inv.email}</td>
                          <td data-label="Role">{inv.role}</td>
                          <td data-label="Status">
                            <span className={`cc-status ${inv.status === 'pending' ? 'warn' : inv.status === 'accepted' ? 'ok' : 'danger'}`}>
                              <span className="cc-status-dot" />
                              {inv.status}
                            </span>
                          </td>
                          <td data-label="Expires" className="cc-row-meta">{new Date(inv.expiresAt).toLocaleString()}</td>
                          <td data-label="Actions">
                            <button
                              type="button"
                              className="cc-btn cc-btn-sm cc-btn-ghost"
                              disabled={busy}
                              aria-label={`Revoke invite for ${inv.email}`}
                              onClick={() => void handleRevokeInvite(inv)}
                            >
                              <Trash2 size={12} /> Revoke
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          </div>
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
          <ModelRoutesPanel
            routes={modelRoutes}
            onAdd={() => setShowAddRouteSheet(true)}
            onTest={() => void handleTestRouterResolve()}
            onToggle={(route) => void handleToggleRoute(route)}
            onDelete={(id) => void handleDeleteRoute(id)}
          />
        </div>
      )}

      {govTab === 'policies' && (
        <div className="cc-grid-2">
          <div className="cc-panel">
            <div className="cc-panel-head">
              <h2 className="cc-panel-title">Governance Policies ({policies.length})</h2>
            </div>
            <div className="cc-row-list">
              {policies.map((p) => (
                <div className="cc-row-item" key={p.id}>
                  <div>
                    <div className="cc-row-title">{p.name}</div>
                    <div className="cc-row-meta">{p.description}</div>
                    <div className="cc-row-meta">Gates: {p.requireApprovalFor.join(', ') || 'None'}</div>
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                    <span className={`cc-status ${p.enforcement === 'enforce' ? 'ok' : 'warn'}`}>
                      <span className="cc-status-dot" />
                      {p.enforcement}
                    </span>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm cc-btn-ghost"
                      onClick={() => void handleDeletePolicy(p.id)}
                      title="Delete policy"
                    >
                      <Trash2 size={12} />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </div>

          <div className="cc-panel">
            <div className="cc-panel-head">
              <h2 className="cc-panel-title">Agent &amp; Workspace Budgets ({budgets.length})</h2>
              <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowAddBudgetSheet(true)}>
                <Plus size={13} aria-hidden="true" /> Add Budget Limit
              </button>
            </div>
            <div className="cc-panel-body">
              {budgets.length === 0 ? (
                <EmptyStateCard
                  title="No budget limits set"
                  description="Configure monthly compute caps per organization, project, or agent."
                  actionLabel="Add Budget Limit"
                  onAction={() => setShowAddBudgetSheet(true)}
                />
              ) : (
                budgets.map((b) => (
                  <div key={b.id} style={{ padding: '8px 0', borderBottom: '1px solid var(--cc-border)', display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                    <div>
                      <div style={{ fontWeight: 500 }}>{b.scopeName}</div>
                      <div className="cc-row-meta">{b.scope} · Alert at {b.alertThresholdPct}%</div>
                    </div>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                      <span className="cc-mono">
                        ${b.spentUsd.toFixed(2)} / ${b.monthlyLimitUsd.toFixed(2)}
                      </span>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm cc-btn-ghost"
                        onClick={() => void handleDeleteBudget(b.id)}
                        title="Delete budget"
                        aria-label={`Delete budget ${b.scopeName}`}
                      >
                        <Trash2 size={12} aria-hidden="true" />
                      </button>
                    </div>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>
      )}

      {govTab === 'audit' && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="kp-view-toolbar">
            <label className="kp-search-field">
              <Search size={14} aria-hidden="true" />
              <input
                type="search"
                placeholder="Search audit events by actor, action, or details..."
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
          </div>

          <div className="cc-panel">
            <div className="cc-panel-head" style={{ flexWrap: 'wrap' }}>
              <div>
                <h2 className="cc-panel-title">Tamper-Evident Audit Log ({filteredAuditLogs.length} events)</h2>
                <span className="cc-panel-sub">SHA-256 hash-chained append-only trail with secret redaction</span>
              </div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                <button type="button" className="cc-btn cc-btn-sm" disabled={busy} onClick={() => void handleExportBackup()}>
                  <Download size={12} aria-hidden="true" /> Export Redacted Backup
                </button>
                <button type="button" className="cc-btn cc-btn-sm" onClick={() => void handleVerifyAuditChain()}>
                  <CheckCircle2 size={12} aria-hidden="true" /> Verify Hash Chain
                </button>
              </div>
            </div>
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
              <EmptyStateCard
                title={auditLogs.length === 0 ? 'No audit events recorded' : 'No matching audit events'}
                description={
                  auditLogs.length === 0
                    ? 'Audit records appear here once actions are executed or when your role includes audit:read.'
                    : 'Clear the search query or outcome filter to view all recorded events.'
                }
                actionLabel={auditLogs.length > 0 ? 'Clear filters' : undefined}
                onAction={() => {
                  setAuditQuery('');
                  setAuditOutcomeFilter('all');
                }}
              />
            ) : (
              <>
                <div className="kp-table-wrap">
                  <table className="cc-table">
                    <thead>
                      <tr>
                        <th>Timestamp</th>
                        <th>Actor</th>
                        <th>Action</th>
                        <th>Outcome</th>
                        <th>Details</th>
                      </tr>
                    </thead>
                    <tbody>
                      {auditSlice.visible.map((ev) => (
                        <tr key={ev.id}>
                          <td data-label="Timestamp" className="cc-mono" style={{ fontSize: 11 }}>{new Date(ev.timestamp).toLocaleString()}</td>
                          <td data-label="Actor">
                            <div>{ev.actorEmail}</div>
                            <div className="cc-row-meta">{ev.actorRole}</div>
                          </td>
                          <td data-label="Action" className="cc-mono">{ev.action}</td>
                          <td data-label="Outcome">
                            <StepStateBadge status={ev.outcome === 'success' ? 'completed' : 'blocked'} detail={ev.outcome} />
                          </td>
                          <td data-label="Details" style={{ color: 'var(--cc-text-2)' }}>{ev.details}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
                {auditSlice.hasMore && (
                  <ListShowMore
                    remaining={auditSlice.remaining}
                    total={auditSlice.total}
                    onShowMore={() => setAuditLimit((n) => n + 20)}
                  />
                )}
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
