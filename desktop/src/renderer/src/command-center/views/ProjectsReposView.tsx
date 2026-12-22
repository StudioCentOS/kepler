import { useMemo, useState, type FormEvent, type ReactElement } from 'react';
import {
  ArrowUpRight,
  BookOpen,
  Cpu,
  FolderGit2,
  GitBranch,
  GitCommit,
  GitPullRequest,
  Plus,
  RefreshCw,
  Search,
  Trash2,
  CheckCircle2,
  XCircle,
  UserPlus,
  UserMinus,
} from 'lucide-react';
import type { EngineeringVertical, KnowledgeDocument, Project, Repository, Task, UserPublic } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { splitProjects } from '../projectGroupSplit';
import { sliceWithShowMore } from '../uiPrimitives';
import { EmptyStateCard, FilterChipBar, ListShowMore, SideSheet, StepStateBadge } from '../components/UiStates';
import { useFolderChoice } from '../components/useFolderChoice';
import { ProjectIntelligencePanel } from './ProjectIntelligencePanel';

interface ProjectsReposViewProps {
  mode: 'projects' | 'repositories';
  projects: Project[];
  focusedProjectId?: string;
  onProjectAction?: (projectId: string, action: 'mission_control' | 'workflows' | 'brain') => void;
  repositories: Repository[];
  tasks: Task[];
  documents: KnowledgeDocument[];
  members: UserPublic[];
  verticals: EngineeringVertical[];
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  hideHeader?: boolean;
}

export function ProjectsReposView({
  mode,
  projects,
  focusedProjectId,
  onProjectAction,
  repositories,
  tasks,
  documents,
  members,
  verticals,
  onRefresh,
  onToast,
  hideHeader = false,
}: ProjectsReposViewProps): ReactElement {
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(focusedProjectId ?? null);
  const [projectSubView, setProjectSubView] = useState<'overview' | 'intelligence'>('overview');
  const [selectedRepoId, setSelectedRepoId] = useState<string | null>(null);
  const [repoTab, setRepoTab] = useState<'prs' | 'commits' | 'workflows' | 'branches' | 'issues' | 'releases'>('prs');
  const [indexingId, setIndexingId] = useState<string | null>(null);
  const [studyingRepoId, setStudyingRepoId] = useState<string | null>(null);
  const folderChoice = useFolderChoice();
  const [quickRepoSlug, setQuickRepoSlug] = useState('');
  const [quickWorktreeBranch, setQuickWorktreeBranch] = useState('');
  const [worktreeBusy, setWorktreeBusy] = useState(false);

  // Create Project Form
  const [showProjectForm, setShowProjectForm] = useState(false);
  const [projName, setProjName] = useState('');
  const [projKey, setProjKey] = useState('');
  const [projDesc, setProjDesc] = useState('');
  const [projEnv, setProjEnv] = useState<Project['environment']>('production');

  // Connect Repo Form
  const [showRepoForm, setShowRepoForm] = useState(false);
  const [repoSlug, setRepoSlug] = useState('');
  const [repoProjectId, setRepoProjectId] = useState(projects[0]?.id ?? '');
  const [busy, setBusy] = useState(false);
  const [syncingId, setSyncingId] = useState<string | null>(null);
  const [memberToAdd, setMemberToAdd] = useState('');
  const [projSearch, setProjSearch] = useState('');
  const [projStatusFilter, setProjStatusFilter] = useState('all');
  const [projLimit, setProjLimit] = useState(15);
  const [repoSearch, setRepoSearch] = useState('');
  const [repoFilter, setRepoFilter] = useState('all');
  const [repoLimit, setRepoLimit] = useState(15);

  const filteredProjects = useMemo(() => {
    const q = projSearch.trim().toLowerCase();
    return projects.filter((p) => {
      if (projStatusFilter !== 'all' && p.status !== projStatusFilter) return false;
      if (!q) return true;
      return `${p.key} ${p.name} ${p.description ?? ''} ${p.environment}`.toLowerCase().includes(q);
    });
  }, [projects, projSearch, projStatusFilter]);
  const { active: activeProjects, archived: archivedProjects } = useMemo(
    () => splitProjects(projects, focusedProjectId),
    [projects, focusedProjectId],
  );
  const hasProjectQuery = Boolean(projSearch.trim()) || projStatusFilter !== 'all';
  const listedProjects = hasProjectQuery ? filteredProjects : activeProjects;

  const filteredRepos = useMemo(() => {
    const q = repoSearch.trim().toLowerCase();
    return repositories.filter((r) => {
      if (repoFilter === 'synced' && r.syncStatus !== 'synced') return false;
      if (repoFilter === 'error' && r.syncStatus !== 'error') return false;
      if (repoFilter === 'local' && r.provider === 'github') return false;
      if (!q) return true;
      return `${r.fullName} ${r.defaultBranch} ${r.provider}`.toLowerCase().includes(q);
    });
  }, [repositories, repoSearch, repoFilter]);

  async function handleUpdateProjectStatus(projectId: string, status: Project['status']): Promise<void> {
    try {
      await api.updateProject(projectId, { status });
      await onRefresh();
      onToast(`Project status set to ${status}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update project');
    }
  }

  async function handleUpdateBuildHost(e: FormEvent<HTMLFormElement>, projectId: string): Promise<void> {
    e.preventDefault();
    const buildHost = String(new FormData(e.currentTarget).get('buildHost') ?? '').trim();
    try {
      await api.updateProject(projectId, { buildHost });
      await onRefresh();
      onToast(buildHost ? `Rust is compiled on ${buildHost}` : 'Rust is compiled on this computer');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update project');
    }
  }

  async function handleUpdateWorkBranch(e: FormEvent<HTMLFormElement>, projectId: string): Promise<void> {
    e.preventDefault();
    const workBranch = String(new FormData(e.currentTarget).get('workBranch') ?? '').trim();
    try {
      await api.updateProject(projectId, { workBranch });
      await onRefresh();
      onToast(workBranch ? `Working branch set to ${workBranch}` : 'Working branch: dev, where the project has it');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update project');
    }
  }

  async function handleDeleteProject(project: Project): Promise<void> {
    try {
      await api.deleteProject(project.id);
      if (selectedProjectId === project.id) setSelectedProjectId(null);
      await onRefresh();
      onToast(`Deleted project ${project.key}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to delete project');
    }
  }

  async function handleAddProjectMember(projectId: string): Promise<void> {
    if (!memberToAdd) return;
    try {
      await api.addProjectMember(projectId, memberToAdd);
      setMemberToAdd('');
      await onRefresh();
      onToast('Member assigned to project');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to assign project member');
    }
  }

  async function handleRemoveProjectMember(projectId: string, userId: string): Promise<void> {
    try {
      await api.removeProjectMember(projectId, userId);
      await onRefresh();
      onToast('Member removed from project');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to remove project member');
    }
  }

  async function handleCreateProject(e: FormEvent): Promise<void> {
    e.preventDefault();
    setBusy(true);
    try {
      await api.createProject({ name: projName, key: projKey, description: projDesc, environment: projEnv });
      setProjName('');
      setProjKey('');
      setProjDesc('');
      setShowProjectForm(false);
      await onRefresh();
      onToast('Project created');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create project');
    } finally {
      setBusy(false);
    }
  }

  async function handleConnectRepo(e: FormEvent): Promise<void> {
    e.preventDefault();
    const targetProject = repoProjectId || projects[0]?.id;
    if (!targetProject) {
      onToast('Create a project first before connecting a GitHub repository');
      return;
    }
    setBusy(true);
    try {
      const { repository } = await api.connectRepository({ fullName: repoSlug, projectId: targetProject });
      setRepoSlug('');
      setShowRepoForm(false);
      setSelectedRepoId(repository.id);
      await onRefresh();
      onToast(
        repository.syncStatus === 'synced'
          ? `Connected & synced ${repository.fullName}`
          : `Connected ${repository.fullName} (sync warning: ${repository.lastSyncError || 'check token'})`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to connect repository');
    } finally {
      setBusy(false);
    }
  }

  async function handleSyncRepo(id: string): Promise<void> {
    setSyncingId(id);
    try {
      const { repository } = await api.syncRepository(id);
      await onRefresh();
      onToast(
        repository.syncStatus === 'synced'
          ? `Synced ${repository.fullName} from GitHub`
          : `Sync error: ${repository.lastSyncError}`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Repository sync failed');
    } finally {
      setSyncingId(null);
    }
  }

  async function handleIndexRepo(id: string): Promise<void> {
    setIndexingId(id);
    try {
      const { index } = await api.indexRepository(id);
      await onRefresh();
      onToast(`Indexed ${index.repositoryFullName} @ ${index.commitSha.slice(0, 10)} (${index.filesIndexed} files, ${index.apiCatalog.length} APIs)`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Repository indexing failed');
    } finally {
      setIndexingId(null);
    }
  }

  async function handleAttachLocalWorkspaceRepo(): Promise<void> {
    const targetProject = repoProjectId || projects[0]?.id;
    if (!targetProject) {
      onToast('Create a project first before attaching a local workspace repository');
      return;
    }
    setBusy(true);
    try {
      const result = await api.chooseAndAttachLocalRepository(targetProject, folderChoice.pick);
      if (!result) return;
      const { repository } = result;
      setSelectedRepoId(repository.id);
      await onRefresh();
      onToast(`Attached local repository ${repository.fullName}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to attach local workspace repository');
    } finally {
      setBusy(false);
    }
  }

  async function handleDisconnectRepo(id: string, fullName: string): Promise<void> {
    try {
      await api.disconnectRepository(id);
      if (selectedRepoId === id) setSelectedRepoId(null);
      await onRefresh();
      onToast(`Disconnected ${fullName}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to disconnect repository');
    }
  }

  async function handleQuickConnectProjectRepo(e: FormEvent, projectId: string): Promise<void> {
    e.preventDefault();
    const clean = quickRepoSlug.trim();
    if (!clean) return;
    setBusy(true);
    try {
      const { repository } = await api.connectRepository({ fullName: clean, projectId });
      setQuickRepoSlug('');
      await onRefresh();
      onToast(`Connected ${repository.fullName} to workspace`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to connect repository');
    } finally {
      setBusy(false);
    }
  }

  async function handleQuickAttachLocalToProject(projectId: string): Promise<void> {
    setBusy(true);
    try {
      const result = await api.chooseAndAttachLocalRepository(projectId, folderChoice.pick);
      if (!result) return;
      await onRefresh();
      onToast(`Attached local repository ${result.repository.fullName}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to attach local repository');
    } finally {
      setBusy(false);
    }
  }

  async function handleStudyProjectRepo(projectId: string, repoId?: string): Promise<void> {
    setStudyingRepoId(repoId || projectId);
    try {
      const res = await api.runRepoStudy({
        projectId,
        repositoryId: repoId,
        autoIngestToBrain: true,
      });
      await onRefresh();
      onToast(
        `Studied ${res.report.repoLabel} (${res.report.scannedFiles} files, ${res.report.insights.length} insights saved to Brain)`,
      );
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Repository study failed');
    } finally {
      setStudyingRepoId(null);
    }
  }

  async function handleCreateProjectWorktree(e: FormEvent, projectId: string): Promise<void> {
    e.preventDefault();
    const branch = quickWorktreeBranch.trim();
    if (!branch) return;
    setWorktreeBusy(true);
    try {
      const res = await api.createWorkspaceWorktree(branch, projectId);
      setQuickWorktreeBranch('');
      await onRefresh();
      onToast(`Created isolated git worktree "${res.worktree.branch}"`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create worktree');
    } finally {
      setWorktreeBusy(false);
    }
  }

  if (mode === 'projects') {
    const activeProject =
      listedProjects.find((p) => p.id === selectedProjectId) ?? listedProjects[0] ?? activeProjects[0] ?? null;
    const projectRepos = activeProject ? repositories.filter((r) => r.projectId === activeProject.id) : [];
    const projectDocs = activeProject ? documents.filter((doc) => doc.projectId === activeProject.id) : [];
    const projectTasks = activeProject ? tasks.filter((t) => t.projectId === activeProject.id) : [];
    const projSlice = sliceWithShowMore(listedProjects, projLimit);

    return (
      <div className="kp-view-page">
        {!hideHeader ? (
          <header className="kp-view-header">
            <div>
              <h1 className="kp-view-title">Projects</h1>
              <p className="kp-view-subtitle">
                Workspaces linking repositories, tasks, documents, and architecture indexes.
              </p>
            </div>
            <div className="kp-view-actions">
              {activeProject && (
                <div className="cc-tabs">
                  <button
                    type="button"
                    className={`cc-tab ${projectSubView === 'overview' ? 'active' : ''}`}
                    onClick={() => setProjectSubView('overview')}
                  >
                    Overview
                  </button>
                  <button
                    type="button"
                    className={`cc-tab ${projectSubView === 'intelligence' ? 'active' : ''}`}
                    style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}
                    onClick={() => setProjectSubView('intelligence')}
                  >
                    <Cpu size={13} aria-hidden="true" />
                    <span>Architecture &amp; files</span>
                  </button>
                </div>
              )}
              <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowProjectForm(true)}>
                <Plus size={14} aria-hidden="true" />
                <span>New Project</span>
              </button>
            </div>
          </header>
        ) : (
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            {activeProject ? (
              <div className="cc-tabs">
                <button
                  type="button"
                  className={`cc-tab ${projectSubView === 'overview' ? 'active' : ''}`}
                  onClick={() => setProjectSubView('overview')}
                >
                  Overview
                </button>
                <button
                  type="button"
                  className={`cc-tab ${projectSubView === 'intelligence' ? 'active' : ''}`}
                  style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}
                  onClick={() => setProjectSubView('intelligence')}
                >
                  <Cpu size={13} aria-hidden="true" />
                  <span>Architecture &amp; files</span>
                </button>
              </div>
            ) : <span />}
            <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowProjectForm(true)}>
              <Plus size={14} aria-hidden="true" />
              <span>New Project</span>
            </button>
          </div>
        )}

        <SideSheet
          open={showProjectForm}
          title="New Project"
          subtitle="Create a workspace to organize repositories, tasks, and agent runs."
          onClose={() => setShowProjectForm(false)}
        >
          <form onSubmit={handleCreateProject} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <div className="cc-field">
              <label className="cc-label">Project Name</label>
              <input className="cc-input" placeholder="Control Plane" value={projName} onChange={(e) => setProjName(e.target.value)} required autoFocus />
            </div>
            <div className="cc-field">
              <label className="cc-label">Project Key</label>
              <input className="cc-input cc-mono" placeholder="CTRL" value={projKey} onChange={(e) => setProjKey(e.target.value)} maxLength={10} />
            </div>
            <div className="cc-field">
              <label className="cc-label">Environment</label>
              <select className="cc-select" value={projEnv} onChange={(e) => setProjEnv(e.target.value as Project['environment'])}>
                <option value="production">Production</option>
                <option value="staging">Staging</option>
                <option value="development">Development</option>
              </select>
            </div>
            <div className="cc-field">
              <label className="cc-label">Description</label>
              <input className="cc-input" placeholder="Scope, ownership, and SLOs" value={projDesc} onChange={(e) => setProjDesc(e.target.value)} />
            </div>
            <div style={{ display: 'flex', gap: 8, marginTop: 6 }}>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Create Project</button>
              <button type="button" className="cc-btn" onClick={() => setShowProjectForm(false)}>Cancel</button>
            </div>
          </form>
        </SideSheet>

        {projects.length === 0 && !hasProjectQuery && (
          <div className="cc-panel kp-project-onboarding" style={{ padding: 20, marginBottom: 14 }}>
            <h2 className="cc-panel-title" style={{ marginBottom: 6 }}>New project</h2>
            <p className="cc-row-meta" style={{ marginBottom: 12 }}>
              Create a project or connect a repository to get started.
            </p>
            <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
              <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowProjectForm(true)}>
                <Plus size={14} aria-hidden="true" /> New project
              </button>
              <button
                type="button"
                className="cc-btn"
                onClick={() => {
                  if (projects.length === 0) setShowProjectForm(true);
                  else setShowRepoForm(true);
                }}
              >
                <FolderGit2 size={14} aria-hidden="true" /> Connect a repository
              </button>
            </div>
          </div>
        )}

        {projectSubView === 'intelligence' && activeProject ? (
          <ProjectIntelligencePanel
            project={activeProject}
            verticals={verticals}
            onRefreshGlobal={onRefresh}
            onToast={onToast}
          />
        ) : (
        <>
          <div className="kp-view-toolbar">
            <label className="kp-search-field">
              <Search size={14} aria-hidden="true" />
              <input
                type="search"
                aria-label="Search projects"
                placeholder="Search projects by key, name, or environment..."
                value={projSearch}
                onChange={(e) => setProjSearch(e.target.value)}
              />
            </label>
            <FilterChipBar
              label="Filter projects by status"
              activeId={projStatusFilter}
              onChange={setProjStatusFilter}
              chips={[
                { id: 'all', label: 'All', count: projects.length },
                { id: 'active', label: 'Active', count: projects.filter((p) => p.status === 'active').length },
                { id: 'paused', label: 'Paused', count: projects.filter((p) => p.status === 'paused').length },
                { id: 'archived', label: 'Archived', count: projects.filter((p) => p.status === 'archived').length },
              ]}
            />
          </div>

          {!(activeProjects.length === 0 && !hasProjectQuery) && (
          <div className="cc-grid-main-side">
            <div className="cc-panel">
              <div className="cc-panel-head">
                <h2 className="cc-panel-title">Projects ({listedProjects.length})</h2>
              </div>
              {projSlice.visible.length === 0 ? (
                <EmptyStateCard
                  title={projects.length === 0 ? 'No projects created yet' : 'No projects match this filter'}
                  description={
                    projects.length === 0
                      ? 'Create a project to attach GitHub repositories, engineering tasks, and agent runs.'
                      : 'Clear the search or status filter to see all projects.'
                  }
                  actionLabel={projects.length === 0 ? 'New Project' : 'Reset Filters'}
                  onAction={() => {
                    if (projects.length === 0) setShowProjectForm(true);
                    else {
                      setProjSearch('');
                      setProjStatusFilter('all');
                    }
                  }}
                />
              ) : (
                <>
                  <div className="kp-table-wrap">
                    <table className="cc-table">
                      <thead>
                        <tr>
                          <th>Key</th>
                          <th>Name</th>
                          <th>Environment</th>
                          <th>Repos</th>
                          <th>Open Tasks</th>
                          <th>Status</th>
                        </tr>
                      </thead>
                      <tbody>
                        {projSlice.visible.map((p) => {
                          const rCount = repositories.filter((r) => r.projectId === p.id).length;
                          const tCount = tasks.filter((t) => t.projectId === p.id && t.status !== 'done').length;
                          return (
                            <tr
                              key={p.id}
                              onClick={() => setSelectedProjectId(p.id)}
                              style={{ cursor: 'pointer', background: activeProject?.id === p.id ? 'var(--cc-accent-subtle)' : undefined }}
                            >
                              <td data-label="Key" className="cc-mono" style={{ fontWeight: 600 }}>{p.key}</td>
                              <td data-label="Name">
                                <div style={{ fontWeight: 500 }}>{p.name}</div>
                                {p.description && <div className="cc-row-meta">{p.description}</div>}
                              </td>
                              <td data-label="Environment">{p.environment}</td>
                              <td data-label="Repos" className="cc-num">{rCount}</td>
                              <td data-label="Open Tasks" className="cc-num">{tCount}</td>
                              <td data-label="Status">
                                <span
                                  className={`cc-status ${p.status === 'active' ? 'ok' : p.status === 'paused' ? 'warn' : ''}`}
                                >
                                  <span className="cc-status-dot" aria-hidden="true" />
                                  {p.status}
                                </span>
                              </td>
                            </tr>
                          );
                        })}
                      </tbody>
                    </table>
                  </div>
                  <ListShowMore
                    remaining={projSlice.remaining}
                    total={projSlice.total}
                    onShowMore={() => setProjLimit((n) => n + 15)}
                  />
                </>
              )}
            </div>

            <div className="cc-panel">
              <div className="cc-panel-head">
                <h2 className="cc-panel-title">{activeProject ? `${activeProject.key} · ${activeProject.name}` : 'Project Details'}</h2>
              {activeProject && (
                <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                  <select
                    className="cc-select"
                    style={{ width: 112, padding: '3px 6px', fontSize: 12 }}
                    value={activeProject.status}
                    onChange={(e) => void handleUpdateProjectStatus(activeProject.id, e.target.value as Project['status'])}
                  >
                    <option value="active">active</option>
                    <option value="paused">paused</option>
                    <option value="archived">archived</option>
                  </select>
                  <button
                    type="button"
                    className="cc-btn cc-btn-sm cc-btn-danger"
                    onClick={() => void handleDeleteProject(activeProject)}
                    title="Delete project"
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
              )}
            </div>
            {activeProject ? (
              <div className="cc-panel-body">
                <div className="cc-row-meta" style={{ marginBottom: 12 }}>
                  Environment: {activeProject.environment} · Status: {activeProject.status} · Updated {new Date(activeProject.updatedAt).toLocaleString()}
                </div>
                <p style={{ margin: '0 0 14px', color: 'var(--cc-text-2)' }}>
                  {activeProject.description || 'No project description provided.'}
                </p>

                <form
                  key={`${activeProject.id}:${activeProject.workBranch ?? ''}`}
                  onSubmit={(e) => void handleUpdateWorkBranch(e, activeProject.id)}
                  style={{ margin: '0 0 14px' }}
                >
                  <label htmlFor="project-work-branch" style={{ display: 'block', fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                    Working branch
                  </label>
                  <div style={{ display: 'flex', gap: 6 }}>
                    <input
                      id="project-work-branch"
                      name="workBranch"
                      className="cc-input cc-mono"
                      style={{ minWidth: 0 }}
                      defaultValue={activeProject.workBranch ?? ''}
                      placeholder="dev"
                      autoComplete="off"
                      spellCheck={false}
                      aria-describedby="project-work-branch-note"
                    />
                    <button type="submit" className="cc-btn cc-btn-sm">Save</button>
                  </div>
                  <p id="project-work-branch-note" className="cc-row-meta" style={{ margin: '6px 0 0' }}>
                    Accepted work is saved and pushed here. It must be on the remote already: if it is not, no work starts.
                  </p>
                </form>

                <form
                  key={`build:${activeProject.id}:${activeProject.buildHost ?? ''}`}
                  onSubmit={(e) => void handleUpdateBuildHost(e, activeProject.id)}
                  style={{ margin: '0 0 14px' }}
                >
                  <label htmlFor="project-build-host" style={{ display: 'block', fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                    Where Rust is compiled
                  </label>
                  <div style={{ display: 'flex', gap: 6 }}>
                    <input
                      id="project-build-host"
                      name="buildHost"
                      className="cc-input cc-mono"
                      style={{ minWidth: 0 }}
                      defaultValue={activeProject.buildHost ?? ''}
                      placeholder="This computer"
                      autoComplete="off"
                      spellCheck={false}
                      aria-describedby="project-build-host-note"
                    />
                    <button type="submit" className="cc-btn cc-btn-sm">Save</button>
                  </div>
                  <p id="project-build-host-note" className="cc-row-meta" style={{ margin: '6px 0 0' }}>
                    Empty is this computer. For a server, write user@host. Kepler sends the files there and runs the check in a sandbox without the network. The server needs bwrap, and the user must be one made only for builds.
                  </p>
                </form>

                {onProjectAction && <div className="vdo-workspace-actions" role="group" aria-label="Project actions">
                  <button className="cc-btn cc-btn-primary" type="button" onClick={() => onProjectAction(activeProject.id, 'mission_control')}>Start agent mission</button>
                  <button className="cc-btn" type="button" onClick={() => onProjectAction(activeProject.id, 'brain')}>Open Brain</button>
                  <button className="cc-btn" type="button" onClick={() => onProjectAction(activeProject.id, 'workflows')}>Open workflows</button>
                </div>}
                <section aria-label="Project documents">
                  <h3>Project documents</h3>
                  {projectDocs.length === 0 ? <p>No project documents yet.</p> : projectDocs.slice(0, 8).map((doc) => (
                    <details key={doc.id}>
                      <summary>{doc.title}</summary>
                      <p className="cc-row-meta">{doc.sourceOfTruth} · {new Date(doc.updatedAt).toLocaleDateString()}</p>
                      <pre style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{doc.contentMarkdown}</pre>
                    </details>
                  ))}
                </section>
                <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6 }}>
                  Project Access Members ({activeProject.memberIds.length})
                </div>
                <div style={{ marginBottom: 10 }}>
                  {activeProject.memberIds.map((uid) => {
                    const m = members.find((u) => u.id === uid);
                    const isOwner = activeProject.ownerId === uid;
                    return (
                      <div key={uid} style={{ padding: '5px 0', borderBottom: '1px solid var(--cc-border)', display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
                        <span>{m ? `${m.name || m.email || uid} (${m.role})` : uid}{isOwner ? ' · owner' : ''}</span>
                        {!isOwner && (
                          <button
                            type="button"
                            className="cc-btn cc-btn-sm cc-btn-ghost"
                            onClick={() => void handleRemoveProjectMember(activeProject.id, uid)}
                            title="Remove member"
                          >
                            <UserMinus size={12} />
                          </button>
                        )}
                      </div>
                    );
                  })}
                </div>
                {members.some((m) => !activeProject.memberIds.includes(m.id)) && (
                  <div style={{ display: 'flex', gap: 6, marginBottom: 14 }}>
                    <select className="cc-select" value={memberToAdd} onChange={(e) => setMemberToAdd(e.target.value)}>
                      <option value="">Assign team member...</option>
                      {members
                        .filter((m) => !activeProject.memberIds.includes(m.id))
                        .map((m) => (
                          <option key={m.id} value={m.id}>{m.name} ({m.role})</option>
                        ))}
                    </select>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={!memberToAdd}
                      onClick={() => void handleAddProjectMember(activeProject.id)}
                    >
                      <UserPlus size={12} /> Add
                    </button>
                  </div>
                )}

                <div style={{ fontWeight: 600, fontSize: 12, marginBottom: 6, display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <span>Linked Repositories ({projectRepos.length})</span>
                  <div style={{ display: 'inline-flex', gap: 6 }}>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={busy}
                      onClick={() => void handleQuickAttachLocalToProject(activeProject.id)}
                    >
                      <FolderGit2 size={12} /> Attach Local
                    </button>
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={studyingRepoId === activeProject.id}
                      onClick={() => void handleStudyProjectRepo(activeProject.id)}
                    >
                      <BookOpen size={12} /> {studyingRepoId === activeProject.id ? 'Studying…' : 'Study Workspace'}
                    </button>
                  </div>
                </div>
                <form
                  className="kp-inline-form"
                  style={{ marginBottom: 10 }}
                  onSubmit={(e) => void handleQuickConnectProjectRepo(e, activeProject.id)}
                >
                  <input
                    aria-label="Connect GitHub repository to project"
                    className="cc-input cc-mono"
                    placeholder="Connect GitHub repo (owner/repo or URL)…"
                    value={quickRepoSlug}
                    onChange={(e) => setQuickRepoSlug(e.target.value)}
                  />
                  <button type="submit" className="cc-btn cc-btn-primary cc-btn-sm" disabled={busy || !quickRepoSlug.trim()}>
                    <Plus size={12} /> Connect
                  </button>
                </form>
                <form
                  className="kp-inline-form"
                  style={{ marginBottom: 10 }}
                  onSubmit={(e) => void handleCreateProjectWorktree(e, activeProject.id)}
                >
                  <input
                    aria-label="Create isolated git worktree branch for project"
                    className="cc-input cc-mono"
                    placeholder="New isolated worktree (e.g. feat/agent-workspace)…"
                    value={quickWorktreeBranch}
                    onChange={(e) => setQuickWorktreeBranch(e.target.value)}
                  />
                  <button type="submit" className="cc-btn cc-btn-sm" disabled={worktreeBusy || !quickWorktreeBranch.trim()}>
                    <GitBranch size={12} /> Create Worktree
                  </button>
                </form>
                {projectRepos.length === 0 ? (
                  <div className="cc-row-meta" style={{ marginBottom: 14 }}>No repositories attached yet. Connect GitHub or attach a local folder above.</div>
                ) : (
                  <div style={{ marginBottom: 14 }}>
                    {projectRepos.map((r) => (
                      <div key={r.id} style={{ padding: '6px 0', borderBottom: '1px solid var(--cc-border)', display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                        <span>
                          <span className="cc-mono">{r.fullName}</span> · {r.defaultBranch} · {r.syncStatus}
                        </span>
                        <button
                          type="button"
                          className="cc-btn cc-btn-sm"
                          disabled={studyingRepoId === r.id}
                          onClick={() => void handleStudyProjectRepo(activeProject.id, r.id)}
                        >
                          <BookOpen size={11} /> {studyingRepoId === r.id ? 'Studying…' : 'Study Repo'}
                        </button>
                      </div>
                    ))}
                  </div>
                )}
                <section aria-label="Project tasks">
                <h3>Tasks ({projectTasks.length})</h3>
                {projectTasks.length === 0 ? (
                  <div className="cc-row-meta">No tasks tracked under this project yet.</div>
                ) : (
                  projectTasks.slice(0, 6).map((t) => (
                    <div key={t.id} style={{ padding: '6px 0', borderBottom: '1px solid var(--cc-border)', display: 'flex', justifyContent: 'space-between' }}>
                      <span><span className="cc-mono" style={{ color: 'var(--cc-text-3)', marginRight: 6 }}>{t.key}</span>{t.title}</span>
                      <span className="cc-row-meta">{t.status.replace('_', ' ')}</span>
                    </div>
                  ))
                )}
                </section>
              </div>
            ) : (
              <div className="cc-empty">Select a project to inspect linked repositories and tasks.</div>
            )}
          </div>
          </div>
          )}
          {archivedProjects.length > 0 && !hasProjectQuery && (
            <details className="kp-past-chats kp-project-archive">
              <summary>Archived ({archivedProjects.length})</summary>
              <div className="cc-row-meta" style={{ padding: '8px 0' }}>
                These projects are outside active work.
              </div>
              <ul style={{ margin: 0, paddingLeft: 18 }}>
                {archivedProjects.map((project) => (
                  <li key={project.id} style={{ padding: '3px 0' }}>
                    <span className="cc-mono">{project.key}</span> · {project.name}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </>
        )}
      </div>
    );
  }

  // Repositories View
  const activeRepo = repositories.find((r) => r.id === selectedRepoId) ?? filteredRepos[0] ?? repositories[0] ?? null;
  const snap = activeRepo?.snapshot ?? null;
  const repoSlice = sliceWithShowMore(filteredRepos, repoLimit);

  return (
    <div className="kp-view-page">
      {folderChoice.sheet}
      {!hideHeader ? (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Repositories</h1>
            <p className="kp-view-subtitle">
              GitHub and local Git repositories with branches, pull requests, CI runs, and code indexing.
            </p>
          </div>
          <div className="kp-view-actions">
            <button type="button" className="cc-btn" disabled={busy || projects.length === 0} onClick={() => void handleAttachLocalWorkspaceRepo()}>
              <FolderGit2 size={14} aria-hidden="true" />
              <span>Attach Local Workspace</span>
            </button>
            <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowRepoForm(true)}>
              <Plus size={14} aria-hidden="true" />
              <span>Connect GitHub Repo</span>
            </button>
          </div>
        </header>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap' }}>
          <button type="button" className="cc-btn cc-btn-sm" disabled={busy || projects.length === 0} onClick={() => void handleAttachLocalWorkspaceRepo()}>
            <FolderGit2 size={14} aria-hidden="true" />
            <span>Attach Local Workspace</span>
          </button>
          <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowRepoForm(true)}>
            <Plus size={14} aria-hidden="true" />
            <span>Connect GitHub Repo</span>
          </button>
        </div>
      )}

      <SideSheet
        open={showRepoForm}
        title="Connect GitHub Repository"
        subtitle="Sync live pull requests, commits, and CI workflows from GitHub."
        onClose={() => setShowRepoForm(false)}
      >
        <form onSubmit={handleConnectRepo} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="cc-field">
            <label className="cc-label">GitHub Repository (owner/repo or URL)</label>
            <input
              className="cc-input cc-mono"
              placeholder="owner/repository"
              value={repoSlug}
              onChange={(e) => setRepoSlug(e.target.value)}
              required
              autoFocus
            />
          </div>
          <div className="cc-field">
            <label className="cc-label">Attach to Project</label>
            <select
              className="cc-select"
              value={repoProjectId || projects[0]?.id || ''}
              onChange={(e) => setRepoProjectId(e.target.value)}
              required
            >
              {projects.length === 0 && <option value="">Create a project first</option>}
              {projects.map((p) => (
                <option key={p.id} value={p.id}>{p.key} · {p.name}</option>
              ))}
            </select>
          </div>
          <p className="cc-row-meta" style={{ margin: 0 }}>
            Public repositories work immediately. Configure GITHUB_TOKEN in Integrations for private repositories.
          </p>
          <div style={{ display: 'flex', gap: 8, marginTop: 6 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || projects.length === 0}>
              {busy ? 'Syncing...' : 'Connect & Sync'}
            </button>
            <button type="button" className="cc-btn" onClick={() => setShowRepoForm(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      <div className="kp-view-toolbar">
        <label className="kp-search-field">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            aria-label="Search repositories"
            placeholder="Search repositories by name, branch, or provider..."
            value={repoSearch}
            onChange={(e) => setRepoSearch(e.target.value)}
          />
        </label>
        <FilterChipBar
          label="Filter repositories"
          activeId={repoFilter}
          onChange={setRepoFilter}
          chips={[
            { id: 'all', label: 'All', count: repositories.length },
            { id: 'synced', label: 'Synced', count: repositories.filter((r) => r.syncStatus === 'synced').length },
            { id: 'error', label: 'Errors', count: repositories.filter((r) => r.syncStatus === 'error').length },
            { id: 'local', label: 'Local', count: repositories.filter((r) => r.provider !== 'github').length },
          ]}
        />
      </div>

      <div className="cc-grid-main-side">
        <div className="cc-panel">
          <div className="cc-panel-head">
            <h2 className="cc-panel-title">Connected Repositories ({filteredRepos.length})</h2>
          </div>
          {repoSlice.visible.length === 0 ? (
            <EmptyStateCard
              title={repositories.length === 0 ? 'No repositories connected' : 'No repositories match this filter'}
              description={
                repositories.length === 0
                  ? 'Connect a GitHub repository or attach a local workspace to inspect pull requests, commits, and CI runs.'
                  : 'Clear the search or status filter to see all repositories.'
              }
              actionLabel={repositories.length === 0 ? 'Connect GitHub Repo' : 'Reset Filters'}
              onAction={() => {
                if (repositories.length === 0) setShowRepoForm(true);
                else {
                  setRepoSearch('');
                  setRepoFilter('all');
                }
              }}
            />
          ) : (
            <>
              <div className="kp-table-wrap">
                <table className="cc-table">
                  <thead>
                    <tr>
                      <th>Repository</th>
                      <th>Branch</th>
                      <th>Open PRs</th>
                      <th>Sync Status</th>
                      <th>Actions</th>
                    </tr>
                  </thead>
                  <tbody>
                    {repoSlice.visible.map((repo) => {
                      const openPrs = repo.snapshot?.pullRequests.filter((p) => p.state === 'open').length ?? 0;
                      return (
                        <tr
                          key={repo.id}
                          onClick={() => setSelectedRepoId(repo.id)}
                          style={{ cursor: 'pointer', background: activeRepo?.id === repo.id ? 'var(--cc-accent-subtle)' : undefined }}
                        >
                          <td data-label="Repository">
                            <div className="cc-mono" style={{ fontWeight: 600 }}>{repo.fullName}</div>
                            <div className="cc-row-meta">
                              {repo.provider} · {repo.visibility}
                              {repo.indexedCommitSha ? ` · idx:${repo.indexedCommitSha.slice(0, 8)} (${repo.indexStatus ?? 'indexed'})` : ` · ${repo.indexStatus ?? 'not_indexed'}`}
                            </div>
                          </td>
                          <td data-label="Branch" className="cc-mono">{repo.defaultBranch}</td>
                          <td data-label="Open PRs" className="cc-num">{openPrs}</td>
                          <td data-label="Sync Status">
                            <span className={`cc-status ${repo.syncStatus === 'synced' ? 'ok' : repo.syncStatus === 'error' ? 'danger' : ''}`}>
                              <span className="cc-status-dot" aria-hidden="true" />
                              {repo.syncStatus}
                            </span>
                          </td>
                          <td data-label="Actions">
                            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }} onClick={(e) => e.stopPropagation()}>
                              <button
                                type="button"
                                className="cc-btn cc-btn-sm cc-btn-primary"
                                onClick={() => void handleIndexRepo(repo.id)}
                                disabled={indexingId === repo.id || !repo.localPath}
                                title={repo.localPath ? 'Run incremental AST & architecture indexing' : 'Attach a local folder to index this repository'}
                              >
                                <Cpu size={12} aria-hidden="true" /> {indexingId === repo.id ? 'Indexing' : 'Index'}
                              </button>
                              {repo.provider === 'github' && (
                                <button
                                  type="button"
                                  className="cc-btn cc-btn-sm"
                                  onClick={() => void handleSyncRepo(repo.id)}
                                  disabled={syncingId === repo.id}
                                >
                                  <RefreshCw size={12} aria-hidden="true" /> {syncingId === repo.id ? 'Syncing' : 'Sync'}
                                </button>
                              )}
                              <button
                                type="button"
                                className="cc-btn cc-btn-sm cc-btn-ghost"
                                onClick={() => void handleDisconnectRepo(repo.id, repo.fullName)}
                                aria-label={`Disconnect ${repo.fullName}`}
                                title="Disconnect repository"
                              >
                                <Trash2 size={12} aria-hidden="true" />
                              </button>
                            </div>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
              <ListShowMore
                remaining={repoSlice.remaining}
                total={repoSlice.total}
                onShowMore={() => setRepoLimit((n) => n + 15)}
              />
            </>
          )}
        </div>

        <div className="cc-panel">
          <div className="cc-panel-head">
            <div>
              <h2 className="cc-panel-title cc-mono">{activeRepo ? activeRepo.fullName : 'Repository Inspector'}</h2>
              {activeRepo && (
                <span className="cc-panel-sub">
                  {activeRepo.lastSyncedAt ? `Synced ${new Date(activeRepo.lastSyncedAt).toLocaleString()}` : 'Not synced yet'}
                </span>
              )}
            </div>
            {activeRepo && (
              <a href={activeRepo.url} target="_blank" rel="noopener noreferrer" className="cc-btn cc-btn-sm">
                GitHub <ArrowUpRight size={12} />
              </a>
            )}
          </div>
          {activeRepo ? (
            <div className="cc-panel-body">
              {activeRepo.lastSyncError && <div className="cc-alert error">{activeRepo.lastSyncError}</div>}
              {snap && (
                <>
                  <div className="cc-row-meta" style={{ marginBottom: 12 }}>
                    {snap.description || 'No repository description'} · {snap.language || 'Mixed'} · {snap.stars} stars · {snap.openIssuesCount} open issues
                  </div>
                  <div className="cc-tabs" style={{ marginBottom: 12 }}>
                    <button type="button" className={`cc-tab ${repoTab === 'prs' ? 'active' : ''}`} onClick={() => setRepoTab('prs')}>
                      PRs ({snap.pullRequests.length})
                    </button>
                    <button type="button" className={`cc-tab ${repoTab === 'commits' ? 'active' : ''}`} onClick={() => setRepoTab('commits')}>
                      Commits ({snap.recentCommits.length})
                    </button>
                    <button type="button" className={`cc-tab ${repoTab === 'workflows' ? 'active' : ''}`} onClick={() => setRepoTab('workflows')}>
                      CI ({snap.workflowRuns.length})
                    </button>
                    <button type="button" className={`cc-tab ${repoTab === 'branches' ? 'active' : ''}`} onClick={() => setRepoTab('branches')}>
                      Branches ({snap.branches.length})
                    </button>
                    <button type="button" className={`cc-tab ${repoTab === 'issues' ? 'active' : ''}`} onClick={() => setRepoTab('issues')}>
                      Issues ({snap.issues.length})
                    </button>
                    <button type="button" className={`cc-tab ${repoTab === 'releases' ? 'active' : ''}`} onClick={() => setRepoTab('releases')}>
                      Releases ({snap.releases.length})
                    </button>
                  </div>

                  <div className="cc-row-list">
                    {repoTab === 'prs' && (snap.pullRequests.length > 0 ? snap.pullRequests.map((pr) => (
                      <div className="cc-row-item" key={pr.number} style={{ padding: '8px 0' }}>
                        <div>
                          <div className="cc-row-title">
                            <GitPullRequest size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                            <a href={pr.url} target="_blank" rel="noopener noreferrer" className="cc-link">#{pr.number} {pr.title}</a>
                          </div>
                          <div className="cc-row-meta">{pr.state} · {pr.headRef} → {pr.baseRef} · {pr.author}</div>
                        </div>
                      </div>
                    )) : <div className="cc-empty">No pull requests returned.</div>)}

                    {repoTab === 'commits' && (snap.recentCommits.length > 0 ? snap.recentCommits.map((c) => (
                      <div className="cc-row-item" key={c.sha} style={{ padding: '8px 0' }}>
                        <div>
                          <div className="cc-row-title">
                            <GitCommit size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />
                            <a href={c.url} target="_blank" rel="noopener noreferrer" className="cc-link">{c.message}</a>
                          </div>
                          <div className="cc-row-meta"><span className="cc-mono">{c.sha}</span> · {c.author} · {c.date ? new Date(c.date).toLocaleString() : ''}</div>
                        </div>
                      </div>
                    )) : <div className="cc-empty">No commits returned.</div>)}

                    {repoTab === 'workflows' && (snap.workflowRuns.length > 0 ? snap.workflowRuns.map((w) => (
                      <div className="cc-row-item" key={w.id} style={{ padding: '8px 0' }}>
                        <div>
                          <div className="cc-row-title">
                            <a href={w.url} target="_blank" rel="noopener noreferrer" className="cc-link">{w.name}</a>
                          </div>
                          <div className="cc-row-meta">{w.branch} · <span className="cc-mono">{w.commitSha}</span></div>
                        </div>
                        <span className={`cc-status ${w.conclusion === 'success' ? 'ok' : w.conclusion === 'failure' ? 'danger' : 'warn'}`}>
                          {w.conclusion === 'success' ? <CheckCircle2 size={12} /> : w.conclusion === 'failure' ? <XCircle size={12} /> : <span className="cc-status-dot" />}
                          {w.conclusion || w.status}
                        </span>
                      </div>
                    )) : <div className="cc-empty">No GitHub Actions runs found.</div>)}

                    {repoTab === 'branches' && (snap.branches.length > 0 ? snap.branches.map((b) => (
                      <div className="cc-row-item" key={b.name} style={{ padding: '8px 0' }}>
                        <div className="cc-mono"><GitBranch size={12} style={{ marginRight: 5, verticalAlign: 'middle' }} />{b.name}</div>
                        <div className="cc-row-meta cc-mono">{b.sha}{b.protected ? ' · protected' : ''}</div>
                      </div>
                    )) : <div className="cc-empty">No branches returned.</div>)}

                    {repoTab === 'issues' && (snap.issues.length > 0 ? snap.issues.map((i) => (
                      <div className="cc-row-item" key={i.number} style={{ padding: '8px 0' }}>
                        <div>
                          <div className="cc-row-title">
                            <a href={i.url} target="_blank" rel="noopener noreferrer" className="cc-link">#{i.number} {i.title}</a>
                          </div>
                          <div className="cc-row-meta">{i.author}{i.labels.length ? ` · ${i.labels.join(', ')}` : ''}</div>
                        </div>
                      </div>
                    )) : <div className="cc-empty">No open issues found.</div>)}

                    {repoTab === 'releases' && (snap.releases.length > 0 ? snap.releases.map((r) => (
                      <div className="cc-row-item" key={r.id} style={{ padding: '8px 0' }}>
                        <div>
                          <div className="cc-row-title">
                            <a href={r.url} target="_blank" rel="noopener noreferrer" className="cc-link">{r.tagName} — {r.name}</a>
                          </div>
                          <div className="cc-row-meta">{r.publishedAt ? new Date(r.publishedAt).toLocaleDateString() : 'Draft'}</div>
                        </div>
                      </div>
                    )) : <div className="cc-empty">No releases published.</div>)}
                  </div>
                </>
              )}
            </div>
          ) : (
            <div className="cc-empty">Select a connected repository to inspect live GitHub telemetry.</div>
          )}
        </div>
      </div>
    </div>
  );
}
