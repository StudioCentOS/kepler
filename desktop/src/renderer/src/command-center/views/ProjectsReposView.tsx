import { useEffect, useMemo, useState, type FormEvent, type ReactElement } from 'react';
import {
  ArrowUpRight,
  BookOpen,
  Network,
  FolderGit2,
  GitBranch,
  GitCommit,
  GitPullRequest,
  Plus,
  Search,
  Trash2,
  CheckCircle2,
  XCircle,
} from 'lucide-react';
import type { EngineeringVertical, KnowledgeDocument, Project, Repository, Task, UserPublic } from '../../../../shared/commandCenter';
import type { TerminalMachine } from '../../../../shared/terminals';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { projectRemoval, removal } from '../installSummary';
import { splitProjects } from '../projectGroupSplit';
import { sliceWithShowMore } from '../uiPrimitives';
import { EmptyStateCard, FilterChipBar, ListShowMore, SideSheet, StepStateBadge } from '../components/UiStates';
import { StatePill, Surface, SurfaceRow } from '../components/Surface';
import { formatRelativeTime } from '../agentManagerHelpers';
import { useFolderChoice } from '../components/useFolderChoice';
import { CodeMap } from '../components/CodeMap';
import { ProjectDefects } from './ProjectDefects';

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

/** One value of a project, written by hand and saved with its own button. */
function TextSetting({ id, name, label, note, value, placeholder, onSubmit }: { id: string; name: string; label: string; note: string; value: string; placeholder: string; onSubmit: (e: FormEvent<HTMLFormElement>) => void }): ReactElement {
  return (
    <form className="kp-sf-field" onSubmit={onSubmit}>
      <div>
        <label htmlFor={id}>{label}</label>
        <p id={`${id}-note`}>{note}</p>
      </div>
      <div className="kp-sf-line">
        <input id={id} name={name} className="cc-input" defaultValue={value} placeholder={placeholder} autoComplete="off" spellCheck={false} aria-describedby={`${id}-note`} />
        <button type="submit" className="cc-btn">Save</button>
      </div>
    </form>
  );
}

/** Where the project lives: a machine the terminals are joined to, and a folder there. */
function HomeSetting({ project, onSave }: { project: Project; onSave: (home: { machine: string; folder: string }) => Promise<void> }): ReactElement {
  const [machines, setMachines] = useState<TerminalMachine[]>([]);
  useEffect(() => {
    let here = true;
    api.terminalMachines().then((told) => { if (here) setMachines(told.machines ?? []); }, () => undefined);
    return () => { here = false; };
  }, []);
  const saved = project.homeMachine ?? '';
  const names = [...new Set([...machines.map((machine) => machine.name), saved])].filter(Boolean);
  return (
    <form
      className="kp-sf-field"
      onSubmit={(event) => {
        event.preventDefault();
        const form = new FormData(event.currentTarget);
        void onSave({ machine: String(form.get('machine') ?? ''), folder: String(form.get('folder') ?? '').trim() });
      }}
    >
      <div>
        <label htmlFor="project-home-folder">Where it lives</label>
        <p id="project-home-note">The machine and the whole path of the folder. Agents started from the Agents page work there, and go on when this computer is off if it is a server.</p>
      </div>
      <div className="kp-sf-line">
        {/* The choice waits for the names: a select without its option would show, and save, another machine. */}
        <select key={names.join()} name="machine" className="cc-select" aria-label="Machine" defaultValue={saved}>
          <option value="">This computer</option>
          {names.map((name) => <option key={name} value={name}>{name}</option>)}
        </select>
        <input id="project-home-folder" name="folder" className="cc-input" defaultValue={project.homeFolder ?? ''} placeholder="/home/me/shop" autoComplete="off" spellCheck={false} aria-describedby="project-home-note" />
        <button type="submit" className="cc-btn">Save</button>
      </div>
    </form>
  );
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
  const { ask, question } = useAsk();
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(focusedProjectId ?? null);
  const [projectSubView, setProjectSubView] = useState<'overview' | 'map'>('overview');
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

  async function handleUpdateHome(projectId: string, home: { machine: string; folder: string }): Promise<void> {
    try {
      await api.updateProject(projectId, { home });
      await onRefresh();
      onToast(home.folder ? 'Agents of this project start there' : 'The project has no folder');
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
      const { repository, files } = await api.indexRepository(id);
      await onRefresh();
      onToast(`${files} files of ${repository.fullName} read`);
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
        {folderChoice.sheet}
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
                    className={`cc-tab ${projectSubView === 'map' ? 'active' : ''}`}
                    style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}
                    onClick={() => setProjectSubView('map')}
                  >
                    <Network size={13} aria-hidden="true" />
                    <span>Code map</span>
                  </button>
                </div>
              )}
              <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowProjectForm(true)}>
                <Plus size={14} aria-hidden="true" />
                <span>New project</span>
              </button>
            </div>
          </header>
        ) : (
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap' }}>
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
                  className={`cc-tab ${projectSubView === 'map' ? 'active' : ''}`}
                  style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}
                  onClick={() => setProjectSubView('map')}
                >
                  <Network size={13} aria-hidden="true" />
                  <span>Code map</span>
                </button>
              </div>
            ) : <span />}
            <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowProjectForm(true)}>
              <Plus size={14} aria-hidden="true" />
              <span>New project</span>
            </button>
          </div>
        )}

        <SideSheet
          open={showProjectForm}
          title="New project"
          subtitle="Its repositories, its team and its work stay together. You can add a repository after."
          onClose={() => setShowProjectForm(false)}
        >
          <form onSubmit={handleCreateProject} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
            <label className="cc-field">
              <span className="cc-label">Name</span>
              <input className="cc-input" placeholder="Shop website" value={projName} onChange={(e) => setProjName(e.target.value)} required autoFocus />
            </label>
            <label className="cc-field">
              <span className="cc-label">Short name, used in the cards</span>
              <input className="cc-input cc-mono" placeholder="SHOP" value={projKey} onChange={(e) => setProjKey(e.target.value)} maxLength={10} />
            </label>
            <label className="cc-field">
              <span className="cc-label">Environment</span>
              <select className="cc-select" value={projEnv} onChange={(e) => setProjEnv(e.target.value as Project['environment'])}>
                <option value="production">Production</option>
                <option value="staging">Staging</option>
                <option value="development">Development</option>
              </select>
            </label>
            <label className="cc-field">
              <span className="cc-label">Description</span>
              <input className="cc-input" placeholder="What it is for" value={projDesc} onChange={(e) => setProjDesc(e.target.value)} />
            </label>
            <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
              <button type="submit" className="cc-btn cc-btn-primary" disabled={busy}>Create the project</button>
              <button type="button" className="cc-btn" onClick={() => setShowProjectForm(false)}>Cancel</button>
            </div>
          </form>
        </SideSheet>

        {projects.length === 0 && !hasProjectQuery && (
          <div className="cc-panel kp-project-onboarding" style={{ padding: 20, marginBottom: 16 }}>
            <h2 className="cc-panel-title" style={{ marginBottom: 8 }}>New project</h2>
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

        {projectSubView === 'map' && activeProject ? (
          <CodeMap project={activeProject} repositories={repositories} onRefresh={onRefresh} />
        ) : (
        <>
          {(projects.length > 8 || hasProjectQuery) && (
          <div className="kp-view-toolbar">
            <label className="kp-search-field">
              <Search size={14} aria-hidden="true" />
              <input
                type="search"
                aria-label="Search projects"
                placeholder="Search projects"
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
          )}

          {!(activeProjects.length === 0 && !hasProjectQuery) && (
          <div className="cc-grid-main-side">
            <Surface title={`All projects (${listedProjects.length})`}>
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
                  <ul className="kp-sf-rows">
                    {projSlice.visible.map((p) => {
                      const rCount = repositories.filter((r) => r.projectId === p.id).length;
                      const tCount = tasks.filter((t) => t.projectId === p.id && t.status !== 'done').length;
                      return (
                        <SurfaceRow
                          key={p.id}
                          title={p.name}
                          note={`${p.key} · ${p.environment} · ${rCount} ${rCount === 1 ? 'repository' : 'repositories'} · ${tCount} open ${tCount === 1 ? 'task' : 'tasks'}`}
                          active={activeProject?.id === p.id}
                          onOpen={() => setSelectedProjectId(p.id)}
                        >
                          <StatePill state={p.status === 'active' ? 'ok' : 'off'}>{p.status}</StatePill>
                        </SurfaceRow>
                      );
                    })}
                  </ul>
                  <ListShowMore
                    remaining={projSlice.remaining}
                    total={projSlice.total}
                    onShowMore={() => setProjLimit((n) => n + 15)}
                  />
                </>
              )}
            </Surface>

            {activeProject ? (
              <div className="kp-settings-shell">
                <Surface
                  title={activeProject.name}
                  note={`${activeProject.key} · ${activeProject.environment} · updated ${formatRelativeTime(activeProject.updatedAt)}`}
                  side={
                    <div className="kp-sf-line">
                      <select
                        className="cc-select"
                        aria-label={`Status of ${activeProject.name}`}
                        value={activeProject.status}
                        onChange={(e) => void handleUpdateProjectStatus(activeProject.id, e.target.value as Project['status'])}
                      >
                        <option value="active">Active</option>
                        <option value="paused">Paused</option>
                        <option value="archived">Archived</option>
                      </select>
                      <button type="button" className="cc-btn" aria-label={`Delete ${activeProject.name}`} title="Delete project" onClick={() => ask(projectRemoval(activeProject.name), () => void handleDeleteProject(activeProject))}>
                        <Trash2 size={14} aria-hidden="true" />
                      </button>
                    </div>
                  }
                >
                  {activeProject.description && <p className="kp-sf-none">{activeProject.description}</p>}
                  <TextSetting
                    key={`branch:${activeProject.id}:${activeProject.workBranch ?? ''}`}
                    id="project-work-branch"
                    name="workBranch"
                    label="Working branch"
                    note="Accepted work is saved and pushed here. If the remote does not have it, no work starts."
                    value={activeProject.workBranch ?? ''}
                    placeholder="dev"
                    onSubmit={(e) => void handleUpdateWorkBranch(e, activeProject.id)}
                  />
                  <TextSetting
                    key={`build:${activeProject.id}:${activeProject.buildHost ?? ''}`}
                    id="project-build-host"
                    name="buildHost"
                    label="Where Rust is compiled"
                    note="Empty is this computer. For a server write user@host: it needs bwrap and a user made only for builds."
                    value={activeProject.buildHost ?? ''}
                    placeholder="This computer"
                    onSubmit={(e) => void handleUpdateBuildHost(e, activeProject.id)}
                  />
                  <HomeSetting key={`home:${activeProject.id}:${activeProject.homeMachine ?? ''}:${activeProject.homeFolder ?? ''}`} project={activeProject} onSave={(home) => handleUpdateHome(activeProject.id, home)} />
                  {onProjectAction && (
                    <div className="kp-sf-line kp-sf-foot" role="group" aria-label="Project actions">
                      <button className="cc-btn cc-btn-primary cc-btn-sm" type="button" onClick={() => onProjectAction(activeProject.id, 'mission_control')}>Open the chat</button>
                      <button className="cc-btn cc-btn-sm" type="button" onClick={() => onProjectAction(activeProject.id, 'brain')}>Brain</button>
                      <button className="cc-btn cc-btn-sm" type="button" onClick={() => onProjectAction(activeProject.id, 'workflows')}>Workflows</button>
                    </div>
                  )}
                </Surface>

                <Surface
                  title={`Repositories (${projectRepos.length})`}
                  side={
                    <div className="kp-sf-line">
                      <button type="button" className="cc-btn cc-btn-sm" disabled={busy} onClick={() => void handleQuickAttachLocalToProject(activeProject.id)}>
                        <FolderGit2 size={13} aria-hidden="true" /> Attach a folder
                      </button>
                      <button type="button" className="cc-btn cc-btn-sm" disabled={studyingRepoId === activeProject.id} onClick={() => void handleStudyProjectRepo(activeProject.id)}>
                        <BookOpen size={13} aria-hidden="true" /> {studyingRepoId === activeProject.id ? 'Studying…' : 'Study all'}
                      </button>
                    </div>
                  }
                >
                  <ul className="kp-sf-rows">
                    {projectRepos.map((r) => (
                      <SurfaceRow key={r.id} title={r.fullName} note={r.defaultBranch}>
                        <StatePill state={r.syncStatus === 'synced' ? 'ok' : r.syncStatus === 'error' ? 'bad' : 'plain'}>{r.syncStatus}</StatePill>
                        <button type="button" className="cc-btn cc-btn-sm" disabled={studyingRepoId === r.id} onClick={() => void handleStudyProjectRepo(activeProject.id, r.id)}>
                          {studyingRepoId === r.id ? 'Studying…' : 'Study'}
                        </button>
                      </SurfaceRow>
                    ))}
                  </ul>
                  <form className="kp-sf-line kp-sf-foot" onSubmit={(e) => void handleQuickConnectProjectRepo(e, activeProject.id)}>
                    <input
                      aria-label="Connect GitHub repository to project"
                      className="cc-input"
                      placeholder="GitHub owner/repo or its address"
                      value={quickRepoSlug}
                      onChange={(e) => setQuickRepoSlug(e.target.value)}
                    />
                    <button type="submit" className="cc-btn" disabled={busy || !quickRepoSlug.trim()}>Connect</button>
                  </form>
                  <details className="kp-sf-more">
                    <summary>New isolated worktree</summary>
                    <form className="kp-sf-line kp-sf-foot" onSubmit={(e) => void handleCreateProjectWorktree(e, activeProject.id)}>
                      <input
                        aria-label="Create isolated git worktree branch for project"
                        className="cc-input"
                        placeholder="Name of the branch"
                        value={quickWorktreeBranch}
                        onChange={(e) => setQuickWorktreeBranch(e.target.value)}
                      />
                      <button type="submit" className="cc-btn" disabled={worktreeBusy || !quickWorktreeBranch.trim()}>Create</button>
                    </form>
                  </details>
                </Surface>

                <ProjectDefects key={activeProject.id} projectId={activeProject.id} onToast={onToast} />

                <Surface title={`People (${activeProject.memberIds.length})`}>
                  <ul className="kp-sf-rows">
                    {activeProject.memberIds.map((uid) => {
                      const m = members.find((u) => u.id === uid);
                      const name = m?.name || m?.email || uid;
                      return (
                        <SurfaceRow key={uid} title={name} note={m?.role}>
                          {activeProject.ownerId === uid ? (
                            <StatePill state="plain">owner</StatePill>
                          ) : (
                            <button type="button" className="cc-btn cc-btn-sm" aria-label={`Remove ${name}`} onClick={() => ask(removal('Remove', name, `They leave the people of ${activeProject.name}. You can add them again.`), () => void handleRemoveProjectMember(activeProject.id, uid))}>Remove</button>
                          )}
                        </SurfaceRow>
                      );
                    })}
                  </ul>
                  {members.some((m) => !activeProject.memberIds.includes(m.id)) && (
                    <div className="kp-sf-line kp-sf-foot">
                      <select className="cc-select" aria-label="Person to add" value={memberToAdd} onChange={(e) => setMemberToAdd(e.target.value)}>
                        <option value="">Add a person</option>
                        {members
                          .filter((m) => !activeProject.memberIds.includes(m.id))
                          .map((m) => (
                            <option key={m.id} value={m.id}>{m.name} ({m.role})</option>
                          ))}
                      </select>
                      <button type="button" className="cc-btn" disabled={!memberToAdd} onClick={() => void handleAddProjectMember(activeProject.id)}>Add</button>
                    </div>
                  )}
                </Surface>

                {projectTasks.length > 0 && (
                  <Surface title={`Tasks (${projectTasks.length})`}>
                    <ul className="kp-sf-rows">
                      {projectTasks.slice(0, 6).map((t) => (
                        <SurfaceRow key={t.id} title={t.title} note={t.key}>
                          <StatePill state={t.status === 'done' ? 'ok' : t.status === 'blocked' ? 'bad' : 'plain'}>{t.status.replace('_', ' ')}</StatePill>
                        </SurfaceRow>
                      ))}
                    </ul>
                  </Surface>
                )}

                {projectDocs.length > 0 && (
                  <Surface title={`Documents (${projectDocs.length})`}>
                    {projectDocs.slice(0, 8).map((doc) => (
                      <details key={doc.id} className="kp-sf-more">
                        <summary>{doc.title}</summary>
                        <div className="kp-sf-body">
                          <p className="cc-row-meta">{doc.sourceOfTruth} · {new Date(doc.updatedAt).toLocaleDateString()}</p>
                          <pre style={{ whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' }}>{doc.contentMarkdown}</pre>
                        </div>
                      </details>
                    ))}
                  </Surface>
                )}
              </div>
            ) : (
              <Surface title="No project chosen" note="Choose one from the list to see its repositories and people." />
            )}
          </div>
          )}
          {archivedProjects.length > 0 && !hasProjectQuery && (
            <details className="kp-past-chats kp-project-archive">
              <summary>Archived ({archivedProjects.length})</summary>
              <div className="cc-row-meta" style={{ padding: '8px 0' }}>
                These projects are outside active work.
              </div>
              <ul style={{ margin: 0, paddingLeft: 20 }}>
                {archivedProjects.map((project) => (
                  <li key={project.id} style={{ padding: '4px 0' }}>
                    <span className="cc-mono">{project.key}</span> · {project.name}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </>
        )}
        {question}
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
              <span>Attach a folder</span>
            </button>
            <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowRepoForm(true)}>
              <Plus size={14} aria-hidden="true" />
              <span>Connect from GitHub</span>
            </button>
          </div>
        </header>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap' }}>
          <button type="button" className="cc-btn cc-btn-sm" disabled={busy || projects.length === 0} onClick={() => void handleAttachLocalWorkspaceRepo()}>
            <FolderGit2 size={14} aria-hidden="true" />
            <span>Attach a folder</span>
          </button>
          <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowRepoForm(true)}>
            <Plus size={14} aria-hidden="true" />
            <span>Connect from GitHub</span>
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
          <label className="cc-field">
            <span className="cc-label">GitHub Repository (owner/repo or URL)</span>
            <input
              className="cc-input cc-mono"
              placeholder="owner/repository"
              value={repoSlug}
              onChange={(e) => setRepoSlug(e.target.value)}
              required
              autoFocus
            />
          </label>
          <label className="cc-field">
            <span className="cc-label">Attach to Project</span>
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
          </label>
          <p className="cc-row-meta" style={{ margin: 0 }}>
            Public repositories work immediately. Configure GITHUB_TOKEN in Integrations for private repositories.
          </p>
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || projects.length === 0}>
              {busy ? 'Syncing...' : 'Connect & Sync'}
            </button>
            <button type="button" className="cc-btn" onClick={() => setShowRepoForm(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      {(repositories.length > 8 || repoSearch || repoFilter !== 'all') && (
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
      )}

      <div className="cc-grid-main-side">
        <Surface title={`Repositories (${filteredRepos.length})`}>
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
              <ul className="kp-sf-rows">
                {repoSlice.visible.map((repo) => {
                  const openPrs = repo.snapshot?.pullRequests.filter((p) => p.state === 'open').length ?? 0;
                  const indexed = repo.indexedCommitSha ? `indexed at ${repo.indexedCommitSha.slice(0, 8)}` : 'not indexed';
                  return (
                    <SurfaceRow
                      key={repo.id}
                      title={repo.fullName}
                      note={`${repo.defaultBranch} · ${repo.provider} · ${repo.visibility} · ${indexed}${repo.provider === 'github' ? ` · ${openPrs} open PRs` : ''}`}
                      active={activeRepo?.id === repo.id}
                      onOpen={() => setSelectedRepoId(repo.id)}
                    >
                      <StatePill state={repo.syncStatus === 'synced' ? 'ok' : repo.syncStatus === 'error' ? 'bad' : 'plain'}>{repo.syncStatus}</StatePill>
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        onClick={() => void handleIndexRepo(repo.id)}
                        disabled={indexingId === repo.id || !repo.localPath}
                        title={repo.localPath ? 'Read what changed in the code' : 'Attach a local folder to index this repository'}
                      >
                        {indexingId === repo.id ? 'Indexing…' : 'Index'}
                      </button>
                      {repo.provider === 'github' && (
                        <button type="button" className="cc-btn cc-btn-sm" onClick={() => void handleSyncRepo(repo.id)} disabled={syncingId === repo.id}>
                          {syncingId === repo.id ? 'Syncing…' : 'Sync'}
                        </button>
                      )}
                      <button
                        type="button"
                        className="cc-btn cc-btn-sm"
                        onClick={() => ask(removal('Disconnect', repo.fullName, 'Kepler forgets it, its code map and the GitHub requests it kept for it.', 'The code stays where it is.'), () => void handleDisconnectRepo(repo.id, repo.fullName))}
                        aria-label={`Disconnect ${repo.fullName}`}
                        title="Disconnect repository"
                      >
                        <Trash2 size={13} aria-hidden="true" />
                      </button>
                    </SurfaceRow>
                  );
                })}
              </ul>
              <ListShowMore
                remaining={repoSlice.remaining}
                total={repoSlice.total}
                onShowMore={() => setRepoLimit((n) => n + 15)}
              />
            </>
          )}
        </Surface>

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
            {activeRepo?.provider === 'github' && (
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
                            <GitPullRequest size={12} style={{ marginRight: 4, verticalAlign: 'middle' }} />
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
                            <GitCommit size={12} style={{ marginRight: 4, verticalAlign: 'middle' }} />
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
                        <div className="cc-mono"><GitBranch size={12} style={{ marginRight: 4, verticalAlign: 'middle' }} />{b.name}</div>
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
                            <a href={r.url} target="_blank" rel="noopener noreferrer" className="cc-link">{r.tagName} · {r.name}</a>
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
      {question}
    </div>
  );
}
