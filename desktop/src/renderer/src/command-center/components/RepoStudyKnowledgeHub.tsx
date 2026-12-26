import { useMemo, useState, type FormEvent } from 'react';
import {
  BookOpen,
  Brain,
  Check,
  Code2,
  GitBranch,
  Lightbulb,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
  Trash2,
} from 'lucide-react';
import type { MemoryEntry, MemoryType, Project, Repository } from '../../../../shared/commandCenter';
import type { RepoStudyInsightRecord, RepoStudyReportRecord } from '../../../../shared/storeCatalog';
import { api } from '../apiClient';
import { useAsk } from './InstallConfirm';
import { removal } from '../installSummary';
import { EmptyStateCard, FilterChipBar, ListShowMore, SideSheet } from './UiStates';

export interface RepoStudyKnowledgeHubProps {
  projects: Project[];
  repositories: Repository[];
  focusedProjectId?: string;
  memoryEntries: MemoryEntry[];
  reports: RepoStudyReportRecord[];
  canWrite: boolean;
  onRefreshAll: () => Promise<void>;
  onRefreshReports: () => Promise<void>;
  onToast: (msg: string) => void;
  hideHeader?: boolean;
  hideMemorySection?: boolean;
}

type MemoryFilterTab =
  | 'all'
  | 'best_practice'
  | 'lesson_learned'
  | 'architecture'
  | 'security_guardrail'
  | 'coding_convention';

const MEMORY_TABS: Array<{ id: MemoryFilterTab; label: string }> = [
  { id: 'all', label: 'All Knowledge' },
  { id: 'best_practice', label: 'Best Practices' },
  { id: 'lesson_learned', label: 'Lessons Learned' },
  { id: 'architecture', label: 'Architecture' },
  { id: 'security_guardrail', label: 'Security' },
  { id: 'coding_convention', label: 'Conventions' },
];

function categoryLabel(cat: RepoStudyInsightRecord['category']): string {
  if (cat === 'best_practice') return 'Best Practice';
  if (cat === 'lesson') return 'Lesson Learned';
  if (cat === 'security') return 'Security';
  return 'Architecture';
}

export function RepoStudyKnowledgeHub({
  projects,
  repositories,
  focusedProjectId,
  memoryEntries,
  reports,
  canWrite,
  onRefreshAll,
  onRefreshReports,
  onToast,
  hideHeader = false,
  hideMemorySection = false,
}: RepoStudyKnowledgeHubProps) {
  const { ask, question } = useAsk();
  const [selectedRepoId, setSelectedRepoId] = useState<string>('');
  const [githubUrl, setGithubUrl] = useState('');
  const [autoIngest, setAutoIngest] = useState(true);
  const [deepAi, setDeepAi] = useState(false);
  const [studying, setStudying] = useState(false);
  const [ingestingId, setIngestingId] = useState<string | null>(null);
  const [activeReportId, setActiveReportId] = useState<string>(reports[0]?.id ?? '');

  // Brain Best Practices & Lessons Library state
  const [memTab, setMemTab] = useState<MemoryFilterTab>('all');
  const [memSearch, setMemSearch] = useState('');
  const [memLimit, setMemLimit] = useState(12);
  const [showAddForm, setShowAddForm] = useState(false);
  const [newTitle, setNewTitle] = useState('');
  const [newContent, setNewContent] = useState('');
  const [newType, setNewType] = useState<MemoryType>('best_practice');
  const [savingRule, setSavingRule] = useState(false);
  const [editingMemoryId, setEditingMemoryId] = useState<string | null>(null);
  const [editTitle, setEditTitle] = useState('');
  const [editContent, setEditContent] = useState('');
  const [editType, setEditType] = useState<MemoryType>('best_practice');

  const activeReport = useMemo(
    () => reports.find((r) => r.id === activeReportId) ?? reports[0] ?? null,
    [reports, activeReportId],
  );

  const activeMemories = useMemo(() => {
    const q = memSearch.trim().toLowerCase();
    return memoryEntries.filter((m) => {
      if (m.status === 'invalidated') return false;
      if (memTab !== 'all') {
        if (memTab === 'architecture') {
          if (m.type !== 'architecture' && m.type !== 'architecture_decision' && m.type !== 'engineering_decision') {
            return false;
          }
        } else if (m.type !== memTab) {
          return false;
        }
      }
      if (!q) return true;
      return `${m.title} ${m.content} ${m.source} ${m.type}`.toLowerCase().includes(q);
    });
  }, [memoryEntries, memTab, memSearch]);

  const counts = useMemo(() => {
    const live = memoryEntries.filter((m) => m.status !== 'invalidated');
    return {
      total: live.length,
      bestPractices: live.filter((m) => m.type === 'best_practice').length,
      lessons: live.filter((m) => m.type === 'lesson_learned').length,
      architecture: live.filter(
        (m) => m.type === 'architecture' || m.type === 'architecture_decision' || m.type === 'engineering_decision',
      ).length,
      security: live.filter((m) => m.type === 'security_guardrail').length,
      conventions: live.filter((m) => m.type === 'coding_convention').length,
    };
  }, [memoryEntries]);

  const handleRunStudy = async (mode: 'local' | 'github') => {
    if (mode === 'github' && !githubUrl.trim()) {
      onToast('Enter a GitHub repository URL or owner/repo slug to study.');
      return;
    }
    setStudying(true);
    try {
      const res = await api.runRepoStudy({
        projectId: focusedProjectId || projects[0]?.id,
        repositoryId: mode === 'local' && selectedRepoId ? selectedRepoId : undefined,
        githubUrl: mode === 'github' ? githubUrl.trim() : undefined,
        autoIngestToBrain: autoIngest,
        deepAiAnalysis: deepAi,
      });
      setActiveReportId(res.report.id);
      if (mode === 'github') setGithubUrl('');
      await Promise.all([onRefreshReports(), onRefreshAll()]);
      onToast(
        `Studied ${res.report.repoLabel} (${res.report.scannedFiles} files, ${res.report.insights.length} insights${res.ingestedMemories.length > 0 ? `, ${res.ingestedMemories.length} saved to Brain` : ''})`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Codebase study failed');
    } finally {
      setStudying(false);
    }
  };

  const handleIngest = async (reportId: string, insightIds?: string[]) => {
    setIngestingId(insightIds?.length === 1 ? insightIds[0] : reportId);
    try {
      const res = await api.ingestRepoStudyInsights(reportId, insightIds);
      await Promise.all([onRefreshReports(), onRefreshAll()]);
      onToast(
        res.ingestedMemories.length > 0
          ? `Ingested ${res.ingestedMemories.length} rule(s) into Central Brain Memory`
          : 'All selected insights are already active in Central Brain Memory',
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to ingest insights');
    } finally {
      setIngestingId(null);
    }
  };

  const handleDeleteReport = async (reportId: string) => {
    try {
      await api.deleteRepoStudyReport(reportId);
      await onRefreshReports();
      onToast('Deleted repo study report');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete report');
    }
  };

  const handleCreateRule = async (e: FormEvent) => {
    e.preventDefault();
    if (newTitle.trim().length < 3 || newContent.trim().length < 5) return;
    setSavingRule(true);
    try {
      await api.createMemoryEntry({
        title: newTitle.trim(),
        content: newContent.trim(),
        type: newType,
        scope: focusedProjectId ? 'project' : 'organization',
        projectId: focusedProjectId || undefined,
        source: 'developer_authored',
      });
      setNewTitle('');
      setNewContent('');
      setShowAddForm(false);
      await onRefreshAll();
      onToast(`Saved "${newTitle.trim()}" to Central Brain Memory`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to save rule');
    } finally {
      setSavingRule(false);
    }
  };

  const handleArchiveMemory = async (entry: MemoryEntry) => {
    try {
      await api.invalidateMemoryEntry(entry.id, 'Archived by developer from Repo Study & Lessons Hub');
      await onRefreshAll();
      onToast(`Archived "${entry.title}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to archive memory');
    }
  };

  const handleSaveEditedMemory = async (entry: MemoryEntry) => {
    if (editTitle.trim().length < 2 || editContent.trim().length < 4) return;
    setSavingRule(true);
    try {
      await api.updateMemoryEntry(entry.id, {
        title: editTitle.trim(),
        content: editContent.trim(),
        type: editType,
      });
      setEditingMemoryId(null);
      await onRefreshAll();
      onToast(`Updated rule "${editTitle.trim()}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update Brain rule');
    } finally {
      setSavingRule(false);
    }
  };

  return (
    <div className="kp-market-wrap">
      {!hideHeader ? (
        <div className="kp-market-header">
          <div>
            <h1 className="kp-market-title">Codebase Study, Best Practices &amp; Lessons</h1>
            <p className="kp-market-sub">
              {reports.length} studied repos · {counts.total} active Brain rules · {counts.bestPractices} best practices · {counts.lessons} lessons learned · {counts.security} security guardrails
            </p>
          </div>
          <div className="kp-market-actions">
            {canWrite && (
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                onClick={() => setShowAddForm((v) => !v)}
              >
                <Plus size={12} />
                Add Rule / Lesson
              </button>
            )}
            <button
              type="button"
              className="cc-btn cc-btn-sm"
              disabled={studying}
              onClick={() => void Promise.all([onRefreshReports(), onRefreshAll()])}
            >
              <RefreshCw size={12} />
              Refresh
            </button>
          </div>
        </div>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap' }}>
          <span className="cc-row-meta">
            {reports.length} studied repos · {counts.total} active Brain rules · {counts.bestPractices} best practices · {counts.lessons} lessons learned · {counts.security} security guardrails
          </span>
          <div className="kp-market-actions">
            {canWrite && (
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                onClick={() => setShowAddForm((v) => !v)}
              >
                <Plus size={12} />
                Add Rule / Lesson
              </button>
            )}
            <button
              type="button"
              className="cc-btn cc-btn-sm"
              disabled={studying}
              onClick={() => void Promise.all([onRefreshReports(), onRefreshAll()])}
            >
              <RefreshCw size={12} />
              Refresh
            </button>
          </div>
        </div>
      )}

      {/* SECTION 1: STUDY LOCAL CODEBASE OR CLONE & STUDY GITHUB REPOSITORY */}
      <section className="kp-study-panel" aria-label="Study codebase or GitHub repository">
        <div className="kp-study-grid">
          <div className="kp-study-box">
            <div className="kp-study-box-head">
              <Code2 size={14} />
              <span>Study Local Workspace / Attached Repo</span>
            </div>
            <p className="kp-study-box-sub">
              Scans directory structure, languages, stack frameworks, security posture, and extracts actionable best practices into Central Brain.
            </p>
            <div className="kp-study-row">
              <select
                aria-label="Choose repository to study"
                className="cc-select"
                value={selectedRepoId}
                onChange={(e) => setSelectedRepoId(e.target.value)}
              >
                <option value="">Current Workspace Checkout</option>
                {repositories.map((repo) => (
                  <option key={repo.id} value={repo.id}>
                    {repo.fullName} {repo.localPath ? '(local)' : '(remote)'}
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="cc-btn cc-btn-primary cc-btn-sm"
                disabled={studying || !canWrite}
                onClick={() => void handleRunStudy('local')}
              >
                <BookOpen size={12} />
                {studying ? 'Studying…' : 'Study Codebase'}
              </button>
            </div>
          </div>

          <div className="kp-study-box">
            <div className="kp-study-box-head">
              <GitBranch size={14} />
              <span>Study Any GitHub Repository</span>
            </div>
            <p className="kp-study-box-sub">
              Clones a public repository safely into workspace storage, studies its patterns & architecture, and feeds lessons to your agents.
            </p>
            <div className="kp-study-row">
              <input
                aria-label="GitHub repository URL or owner/repo"
                className="cc-input cc-mono"
                placeholder="owner/repo or https://github.com/owner/repo"
                value={githubUrl}
                onChange={(e) => setGithubUrl(e.target.value)}
              />
              <button
                type="button"
                className="cc-btn cc-btn-sm"
                disabled={studying || !canWrite || !githubUrl.trim()}
                onClick={() => void handleRunStudy('github')}
              >
                <Sparkles size={12} />
                Clone & Study
              </button>
            </div>
          </div>
        </div>

        <div className="kp-study-options">
          <label className="kp-study-check">
            <input
              type="checkbox"
              checked={autoIngest}
              onChange={(e) => setAutoIngest(e.target.checked)}
            />
            <span>Auto-ingest extracted best practices & lessons into Central Brain Memory</span>
          </label>
          <label className="kp-study-check">
            <input
              type="checkbox"
              checked={deepAi}
              onChange={(e) => setDeepAi(e.target.checked)}
            />
            <span>Enrich with Gemini deep architecture analysis</span>
          </label>
        </div>
      </section>

      {/* SECTION 2: ACTIVE STUDY REPORT RESULTS */}
      {reports.length > 0 && activeReport && (
        <section className="cc-stack-md" aria-label="Repository study report">
          <div className="kp-market-inline-bar">
            <div style={{ display: 'flex', alignItems: 'center', gap: 12, flexWrap: 'wrap' }}>
              <span className="kp-market-section-title" style={{ margin: 0 }}>
                Study Report · {activeReport.repoLabel}
              </span>
              {reports.length > 1 && (
                <select
                  aria-label="Switch studied repository report"
                  className="ag-inline-select"
                  value={activeReport.id}
                  onChange={(e) => setActiveReportId(e.target.value)}
                >
                  {reports.map((r) => (
                    <option key={r.id} value={r.id}>
                      {r.repoLabel} ({r.scannedFiles} files)
                    </option>
                  ))}
                </select>
              )}
            </div>

            <div style={{ display: 'flex', gap: 8 }}>
              {canWrite && activeReport.insights.some((i) => !i.ingestedMemoryId) && (
                <button
                  type="button"
                  className="cc-btn cc-btn-primary cc-btn-sm"
                  disabled={ingestingId === activeReport.id}
                  onClick={() => void handleIngest(activeReport.id)}
                >
                  <Brain size={12} />
                  {ingestingId === activeReport.id ? 'Ingesting…' : 'Ingest All to Brain'}
                </button>
              )}
              {canWrite && (
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  aria-label="Delete study report"
                  onClick={() => ask(removal('Delete', 'this study report', 'The report and its findings are deleted.', 'What was already added to the Brain stays.'), () => void handleDeleteReport(activeReport.id))}
                >
                  <Trash2 size={12} />
                </button>
              )}
            </div>
          </div>

          <div className="kp-study-metrics-bar">
            <span>
              <strong>{activeReport.scannedFiles.toLocaleString()}</strong> files scanned
            </span>
            <span>·</span>
            <span>
              <strong>Languages:</strong>{' '}
              {Object.entries(activeReport.languages)
                .sort((a, b) => b[1] - a[1])
                .slice(0, 6)
                .map(([lang, count]) => `${lang} (${count})`)
                .join(', ') || 'none'}
            </span>
            {activeReport.stackSignals.length > 0 && (
              <>
                <span>·</span>
                <span>
                  <strong>Stack:</strong> {activeReport.stackSignals.join(', ')}
                </span>
              </>
            )}
          </div>

          {activeReport.aiSummary && (
            <div className="kp-study-summary-note">
              <strong>Gemini Architecture Summary:</strong> {activeReport.aiSummary}
            </div>
          )}

          <div className="kp-market-grid">
            {activeReport.insights.map((ins) => (
              <div key={ins.id} className="kp-market-card">
                <div className="kp-market-card-head">
                  <div style={{ minWidth: 0 }}>
                    <div className="kp-market-card-name">{ins.title}</div>
                    <div className="kp-market-card-slug cc-mono">
                      {categoryLabel(ins.category)} · confidence {Math.round(ins.confidence * 100)}%
                    </div>
                  </div>
                </div>
                <p className="kp-market-card-desc">{ins.detail}</p>
                {ins.evidencePaths.length > 0 && (
                  <div className="cc-row-meta cc-mono" style={{ marginTop: 0 }}>
                    Evidence: {ins.evidencePaths.slice(0, 4).join(', ')}
                  </div>
                )}
                <div className="kp-market-card-foot">
                  <span className="cc-row-meta" style={{ marginTop: 0 }}>
                    {ins.ingestedMemoryId ? 'Active in Central Brain' : 'Ready to ingest'}
                  </span>
                  <button
                    type="button"
                    className={ins.ingestedMemoryId ? 'cc-btn cc-btn-sm' : 'cc-btn cc-btn-primary cc-btn-sm'}
                    disabled={!canWrite || Boolean(ins.ingestedMemoryId) || ingestingId === ins.id}
                    onClick={() => void handleIngest(activeReport.id, [ins.id])}
                  >
                    {ins.ingestedMemoryId ? <Check size={12} /> : <Brain size={12} />}
                    {ins.ingestedMemoryId ? 'In Brain' : 'Save to Brain'}
                  </button>
                </div>
              </div>
            ))}
          </div>
        </section>
      )}

      {/* SECTION 3: LIVE CENTRAL BRAIN BEST PRACTICES & LESSONS LEARNED LIBRARY */}
      {!hideMemorySection ? (
      <section className="cc-stack-md" aria-label="Central Brain Best Practices and Lessons Library">
        <div className="kp-view-toolbar">
          <FilterChipBar
            ariaLabel="Filter Brain memory by type"
            selectedId={memTab}
            onSelect={(id) => {
              setMemTab(id as MemoryFilterTab);
              setMemLimit(12);
            }}
            options={[
              { id: 'all', label: 'All Knowledge', count: counts.total },
              { id: 'best_practice', label: 'Best Practices', count: counts.bestPractices },
              { id: 'lesson_learned', label: 'Lessons Learned', count: counts.lessons },
              { id: 'architecture', label: 'Architecture', count: counts.architecture },
              { id: 'security_guardrail', label: 'Security', count: counts.security },
              { id: 'coding_convention', label: 'Conventions', count: counts.conventions },
            ]}
          />
          <div className="kp-search-field">
            <Search size={14} aria-hidden="true" />
            <input
              className="cc-input"
              aria-label="Search Best Practices and Lessons Learned"
              placeholder="Search Brain best practices, lessons, conventions..."
              value={memSearch}
              onChange={(e) => {
                setMemSearch(e.target.value);
                setMemLimit(12);
              }}
            />
          </div>
        </div>

        <SideSheet
          open={showAddForm && canWrite}
          title="Add Rule or Lesson"
          subtitle="Save an engineering rule directly to Central Brain Memory."
          onClose={() => setShowAddForm(false)}
        >
          <form className="cc-stack-md" onSubmit={(e) => void handleCreateRule(e)}>
            <input
              aria-label="Rule or lesson title"
              className="cc-input"
              placeholder="Rule or lesson title (e.g. Validate external URLs against private IP ranges)"
              value={newTitle}
              onChange={(e) => setNewTitle(e.target.value)}
              required
            />
            <select
              aria-label="Knowledge rule type"
              className="cc-select"
              value={newType}
              onChange={(e) => setNewType(e.target.value as MemoryType)}
            >
              <option value="best_practice">Best Practice</option>
              <option value="lesson_learned">Lesson Learned</option>
              <option value="architecture">Architecture</option>
              <option value="security_guardrail">Security Guardrail</option>
              <option value="coding_convention">Coding Convention</option>
            </select>
            <textarea
              aria-label="Rule or lesson details"
              className="cc-textarea"
              rows={5}
              placeholder="Describe the engineering invariant, lesson learned from production/PRs, or pattern every agent should follow..."
              value={newContent}
              onChange={(e) => setNewContent(e.target.value)}
              required
            />
            <div className="kp-market-form-foot">
              <button type="button" className="cc-btn kp-touch-btn" onClick={() => setShowAddForm(false)}>
                Cancel
              </button>
              <button
                type="submit"
                className="cc-btn cc-btn-primary kp-touch-btn"
                disabled={savingRule || newTitle.trim().length < 3 || newContent.trim().length < 5}
              >
                Save to Central Brain
              </button>
            </div>
          </form>
        </SideSheet>

        {activeMemories.length === 0 ? (
          <EmptyStateCard
            icon={<Lightbulb size={20} />}
            title="No matching knowledge rules"
            description={
              memSearch
                ? `No rules match "${memSearch}". Clear your search or add a new rule.`
                : 'Study a repository above or add a rule so every agent shares the same lessons.'
            }
            actionLabel={memSearch ? 'Clear search' : canWrite ? 'Add Rule / Lesson' : undefined}
            onAction={memSearch ? () => setMemSearch('') : canWrite ? () => setShowAddForm(true) : undefined}
          />
        ) : (
          <>
            <div className="kp-market-grid">
              {activeMemories.slice(0, memLimit).map((entry) => {
                const isEditing = editingMemoryId === entry.id;
                return (
                  <div key={entry.id} className="kp-market-card">
                    {isEditing ? (
                      <div className="cc-stack-sm">
                        <input
                          aria-label="Edit rule title"
                          className="cc-input"
                          value={editTitle}
                          onChange={(e) => setEditTitle(e.target.value)}
                        />
                        <select
                          aria-label="Edit rule category"
                          className="cc-select"
                          value={editType}
                          onChange={(e) => setEditType(e.target.value as MemoryType)}
                        >
                          <option value="best_practice">Best Practice</option>
                          <option value="lesson_learned">Lesson Learned</option>
                          <option value="architecture">Architecture</option>
                          <option value="security_guardrail">Security Guardrail</option>
                          <option value="coding_convention">Coding Convention</option>
                        </select>
                        <textarea
                          aria-label="Edit rule details"
                          className="cc-textarea"
                          rows={3}
                          value={editContent}
                          onChange={(e) => setEditContent(e.target.value)}
                        />
                        <div className="kp-market-card-foot">
                          <button type="button" className="cc-btn cc-btn-sm" onClick={() => setEditingMemoryId(null)}>
                            Cancel
                          </button>
                          <button
                            type="button"
                            className="cc-btn cc-btn-primary cc-btn-sm"
                            disabled={savingRule || editTitle.trim().length < 2 || editContent.trim().length < 4}
                            onClick={() => void handleSaveEditedMemory(entry)}
                          >
                            <Check size={12} /> Save Rule
                          </button>
                        </div>
                      </div>
                    ) : (
                      <>
                        <div className="kp-market-card-head">
                          <div style={{ minWidth: 0 }}>
                            <div className="kp-market-card-name">{entry.title}</div>
                            <div className="kp-market-card-slug cc-mono">
                              {entry.type.replace(/_/g, ' ')} · {entry.scope} · {entry.source}
                            </div>
                          </div>
                        </div>
                        <p className="kp-market-card-desc">{entry.content}</p>
                        <div className="kp-market-card-foot">
                          <span className="cc-row-meta" style={{ marginTop: 0 }}>
                            v{entry.version} · active in agent prompts
                          </span>
                          {canWrite && (
                            <div style={{ display: 'inline-flex', gap: 8 }}>
                              <button
                                type="button"
                                className="cc-btn cc-btn-sm"
                                onClick={() => {
                                  setEditingMemoryId(entry.id);
                                  setEditTitle(entry.title);
                                  setEditContent(entry.content);
                                  setEditType(entry.type);
                                }}
                              >
                                <Pencil size={11} /> Edit
                              </button>
                              <button
                                type="button"
                                className="cc-btn cc-btn-sm"
                                onClick={() => void handleArchiveMemory(entry)}
                              >
                                Archive
                              </button>
                            </div>
                          )}
                        </div>
                      </>
                    )}
                  </div>
                );
              })}
            </div>
            <ListShowMore
              remaining={activeMemories.length - memLimit}
              total={activeMemories.length}
              onShowMore={() => setMemLimit((n) => n + 12)}
            />
          </>
        )}
      </section>
      ) : null}
      {question}
    </div>
  );
}
