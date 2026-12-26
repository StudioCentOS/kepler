import { TaskTreeBoard } from './TaskTreeBoard';
import { HandoffsPanel } from './HandoffsPanel';
import type { TaskFilter } from '../taskTree';
import { useEffect, useMemo, useState, type FormEvent, type ReactElement } from 'react';
import { ArrowUpRight, Plus, Search, Trash2 } from 'lucide-react';
import type { Agent, Project, Repository, Task, TaskPriority, TaskStatus, UserPublic } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { sliceWithShowMore } from '../uiPrimitives';
import { taskAttention, taskStatusLabel } from '../agentStatus';
import { AttentionGlyph, TaskStatusBadge } from '../components/AttentionBadge';
import { TaskWorkspaceAction } from '../components/TaskWorkspaceAction';
import { ConfirmDialog, EmptyStateCard, FilterChipBar, ListShowMore, SideSheet } from '../components/UiStates';

interface TasksViewProps {
  tasks: Task[];
  projects: Project[];
  repositories: Repository[];
  members: UserPublic[];
  agents: Agent[];
  currentUser: UserPublic;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  hideHeader?: boolean;
  treeFilter?: TaskFilter;
}

type ViewTab = 'list' | 'tree' | 'my_work' | 'blocked' | 'completed';

const STATUSES: TaskStatus[] = ['backlog', 'todo', 'in_progress', 'in_review', 'blocked', 'done'];
const STATUS_LABELS: Record<TaskStatus, string> = {
  backlog: taskStatusLabel('backlog'),
  todo: taskStatusLabel('todo'),
  in_progress: taskStatusLabel('in_progress'),
  in_review: taskStatusLabel('in_review'),
  blocked: taskStatusLabel('blocked'),
  done: taskStatusLabel('done'),
};
const PRIORITIES: TaskPriority[] = ['critical', 'high', 'medium', 'low'];

interface InspectorProps {
  task: Task;
  projectName: string;
  projects: Project[];
  repositories: Repository[];
  repositoryName?: string;
  members: UserPublic[];
  agents: Agent[];
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
  onDeleted: () => void;
}

function TaskInspector({
  task,
  projectName,
  projects,
  repositories,
  repositoryName,
  members,
  agents,
  onRefresh,
  onToast,
  onDeleted,
}: InspectorProps): ReactElement {
  const [title, setTitle] = useState(task.title);
  const [description, setDescription] = useState(task.description);
  const [status, setStatus] = useState<TaskStatus>(task.status);
  const [priority, setPriority] = useState<TaskPriority>(task.priority);
  const [assigneeUserId, setAssigneeUserId] = useState(task.assigneeUserId ?? '');
  const [assigneeAgentId, setAssigneeAgentId] = useState(task.assigneeAgentId ?? '');
  const [dueDate, setDueDate] = useState(task.dueDate?.slice(0, 10) ?? '');
  const [linkedPrUrl, setLinkedPrUrl] = useState(task.linkedPrUrl ?? '');
  const [blockedReason, setBlockedReason] = useState(task.blockedReason ?? '');
  const [blockedBy, setBlockedBy] = useState(task.blockedBy ?? '');
  const [evidenceInput, setEvidenceInput] = useState('');
  const [busy, setBusy] = useState(false);
  const [evidenceBusy, setEvidenceBusy] = useState(false);
  const [error, setError] = useState('');
  const [saved, setSaved] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [deleting, setDeleting] = useState(false);

  const syncFields = (): void => {
    setTitle(task.title);
    setDescription(task.description);
    setStatus(task.status);
    setPriority(task.priority);
    setAssigneeUserId(task.assigneeUserId ?? '');
    setAssigneeAgentId(task.assigneeAgentId ?? '');
    setDueDate(task.dueDate?.slice(0, 10) ?? '');
    setLinkedPrUrl(task.linkedPrUrl ?? '');
    setBlockedReason(task.blockedReason ?? '');
    setBlockedBy(task.blockedBy ?? '');
  };

  const reset = (): void => {
    syncFields();
    setError('');
    setSaved(false);
  };

  useEffect(() => {
    syncFields();
    // The draft follows any saved refresh of the selected task.
  }, [task.updatedAt]); // eslint-disable-line react-hooks/exhaustive-deps

  async function handleSave(e: FormEvent): Promise<void> {
    e.preventDefault();
    const nextTitle = title.trim();
    if (nextTitle.length < 2) {
      setError('Title needs at least 2 characters.');
      return;
    }
    setBusy(true);
    setError('');
    setSaved(false);
    try {
      await api.updateTask(task.id, {
        title: nextTitle,
        description,
        status,
        priority,
        assigneeUserId: assigneeUserId || '',
        assigneeAgentId: assigneeAgentId || '',
        dueDate: dueDate || '',
        linkedPrUrl: linkedPrUrl.trim(),
        blockedReason: status === 'blocked' ? blockedReason.trim() : '',
        blockedBy: status === 'blocked' ? blockedBy.trim() : '',
      });
      await onRefresh();
      setSaved(true);
      onToast(`Updated ${task.key}`);
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to save task');
    } finally {
      setBusy(false);
    }
  }

  async function handleAddEvidence(e: FormEvent): Promise<void> {
    e.preventDefault();
    const note = evidenceInput.trim();
    if (!note) return;
    setEvidenceBusy(true);
    setError('');
    try {
      await api.updateTask(task.id, { addEvidence: note });
      setEvidenceInput('');
      await onRefresh();
      onToast('Evidence attached to task');
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to add evidence');
    } finally {
      setEvidenceBusy(false);
    }
  }

  async function handleDelete(): Promise<void> {
    setDeleting(true);
    setError('');
    try {
      await api.deleteTask(task.id);
      setConfirmDelete(false);
      await onRefresh();
      setDeleting(false);
      onDeleted();
      onToast(`Deleted task ${task.key}`);
    } catch (err) {
      setDeleting(false);
      setConfirmDelete(false);
      setError(err instanceof Error ? err.message : 'Failed to delete task');
    }
  }

  return (
    <>
      <p className="cc-row-meta" style={{ marginBottom: 12 }}>
        Project {projectName}
        {repositoryName ? ` · Repository ${repositoryName}` : ''}
        {task.linkedPrUrl ? (
          <>
            {' · '}
            <a href={task.linkedPrUrl} target="_blank" rel="noopener noreferrer" className="cc-link">
              Pull request <ArrowUpRight size={12} style={{ verticalAlign: 'middle' }} aria-hidden="true" />
            </a>
          </>
        ) : null}
      </p>
      <div className="kp-task-inspector-bar">
        <TaskStatusBadge status={task.status} showAttention />
        <TaskWorkspaceAction
          task={task}
          projects={projects}
          repositories={repositories}
          onCreated={onRefresh}
          onToast={onToast}
        />
      </div>
      {error && <p className="kp-task-feedback is-bad" role="alert">{error}</p>}
      <form className="kp-task-form" onSubmit={handleSave}>
        <div className="cc-field">
          <label className="cc-label" htmlFor="task-edit-title">Title</label>
          <input
            id="task-edit-title"
            className="cc-input"
            maxLength={200}
            value={title}
            onChange={(e) => { setTitle(e.target.value); setSaved(false); }}
          />
        </div>
        <div className="cc-field">
          <label className="cc-label" htmlFor="task-edit-description">Description</label>
          <textarea
            id="task-edit-description"
            className="cc-textarea"
            rows={3}
            maxLength={4000}
            value={description}
            onChange={(e) => { setDescription(e.target.value); setSaved(false); }}
            placeholder="Technical scope, verification steps, and rollback criteria"
          />
        </div>
        <div className="cc-grid-2">
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-edit-status">Status</label>
            <select
              id="task-edit-status"
              className="cc-select"
              value={status}
              onChange={(e) => { setStatus(e.target.value as TaskStatus); setSaved(false); }}
            >
              {STATUSES.map((s) => (
                <option key={s} value={s}>{STATUS_LABELS[s]}</option>
              ))}
            </select>
          </div>
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-edit-priority">Priority</label>
            <select
              id="task-edit-priority"
              className="cc-select"
              value={priority}
              onChange={(e) => { setPriority(e.target.value as TaskPriority); setSaved(false); }}
            >
              {PRIORITIES.map((p) => (
                <option key={p} value={p}>{p}</option>
              ))}
            </select>
          </div>
        </div>
        <div className="cc-grid-2">
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-edit-human">Human assignee</label>
            <select
              id="task-edit-human"
              className="cc-select"
              value={assigneeUserId}
              onChange={(e) => { setAssigneeUserId(e.target.value); setSaved(false); }}
            >
              <option value="">Unassigned</option>
              {members.map((m) => (
                <option key={m.id} value={m.id}>{m.name}</option>
              ))}
            </select>
          </div>
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-edit-agent">AI agent</label>
            <select
              id="task-edit-agent"
              className="cc-select"
              value={assigneeAgentId}
              onChange={(e) => { setAssigneeAgentId(e.target.value); setSaved(false); }}
            >
              <option value="">None</option>
              {agents.map((a) => (
                <option key={a.id} value={a.id}>{a.name}</option>
              ))}
            </select>
          </div>
        </div>
        <div className="cc-grid-2">
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-edit-due">Due date</label>
            <input
              id="task-edit-due"
              type="date"
              className="cc-input"
              value={dueDate}
              onChange={(e) => { setDueDate(e.target.value); setSaved(false); }}
            />
          </div>
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-edit-pr">Linked pull request URL</label>
            <input
              id="task-edit-pr"
              type="url"
              className="cc-input"
              placeholder="https://github.com/org/repo/pull/42"
              value={linkedPrUrl}
              onChange={(e) => { setLinkedPrUrl(e.target.value); setSaved(false); }}
            />
          </div>
        </div>
        {status === 'blocked' && (
          <div className="cc-grid-2">
            <div className="cc-field">
              <label className="cc-label" htmlFor="task-edit-blocked-reason">Blocked reason</label>
              <input
                id="task-edit-blocked-reason"
                className="cc-input"
                maxLength={400}
                placeholder="Waiting on staging DB migration"
                value={blockedReason}
                onChange={(e) => { setBlockedReason(e.target.value); setSaved(false); }}
              />
            </div>
            <div className="cc-field">
              <label className="cc-label" htmlFor="task-edit-blocked-by">Blocked by</label>
              <input
                id="task-edit-blocked-by"
                className="cc-input"
                maxLength={120}
                placeholder="Infra Security"
                value={blockedBy}
                onChange={(e) => { setBlockedBy(e.target.value); setSaved(false); }}
              />
            </div>
          </div>
        )}
        <div className="kp-task-actions">
          <button type="submit" className="cc-btn cc-btn-primary cc-btn-sm" disabled={busy || title.trim().length < 2}>
            {busy ? 'Saving…' : 'Save changes'}
          </button>
          <button type="button" className="cc-btn cc-btn-sm" onClick={reset} disabled={busy}>
            Reset
          </button>
          {saved && <span className="kp-task-feedback" role="status">Saved</span>}
        </div>
      </form>

      <section className="kp-task-section" aria-label="Evidence">
        <h3 className="kp-task-section-title">Evidence ({task.evidence.length})</h3>
        {task.evidence.length === 0 ? (
          <p className="cc-row-meta">No evidence attached yet.</p>
        ) : (
          task.evidence.map((ev, index) => (
            <div key={index} className="cc-row-meta" style={{ padding: '4px 0', borderBottom: '1px solid var(--cc-border)' }}>
              {ev}
            </div>
          ))
        )}
        <form onSubmit={handleAddEvidence} className="kp-task-evidence">
          <input
            className="cc-input"
            aria-label="Evidence note"
            placeholder="Attach test output, commit SHA, or artifact note"
            value={evidenceInput}
            onChange={(e) => setEvidenceInput(e.target.value)}
          />
          <button type="submit" className="cc-btn cc-btn-sm" disabled={evidenceBusy || !evidenceInput.trim()}>
            {evidenceBusy ? 'Adding…' : 'Add evidence'}
          </button>
        </form>
      </section>

      <details className="kp-task-section">
        <summary className="kp-task-section-title">History ({task.events.length})</summary>
        {task.events.length === 0 ? (
          <p className="cc-row-meta">No events yet.</p>
        ) : (
          task.events.map((ev) => (
            <div key={ev.id} className="cc-row-meta" style={{ padding: '4px 0', borderBottom: '1px solid var(--cc-border)' }}>
              {ev.actor}: {ev.summary} · {new Date(ev.timestamp).toLocaleString()}
            </div>
          ))
        )}
      </details>

      <div className="kp-task-actions kp-task-section">
        <button
          type="button"
          className="cc-btn cc-btn-sm cc-btn-danger"
          onClick={() => setConfirmDelete(true)}
          title="Delete task"
        >
          <Trash2 size={12} aria-hidden="true" /> Delete task
        </button>
      </div>

      <ConfirmDialog
        open={confirmDelete}
        title={`Delete ${task.key}?`}
        description="This removes the task, its evidence and its sub-card links. This cannot be undone."
        confirmLabel="Delete permanently"
        tone="danger"
        busy={deleting}
        onCancel={() => setConfirmDelete(false)}
        onConfirm={handleDelete}
      />
    </>
  );
}

export function TasksView({
  tasks,
  projects,
  repositories,
  members,
  agents,
  currentUser,
  onRefresh,
  onToast,
  hideHeader = false,
  treeFilter,
}: TasksViewProps): ReactElement {
  const [viewTab, setViewTab] = useState<ViewTab>(treeFilter ? 'tree' : 'list');
  useEffect(() => {
    if (treeFilter) setViewTab('tree');
    if (treeFilter?.taskId) setSelectedTaskId(treeFilter.taskId);
  }, [treeFilter]);
  const [projectFilter, setProjectFilter] = useState<string>('all');
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(null);
  const [showCreate, setShowCreate] = useState(false);

  // Create form state
  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [projectId, setProjectId] = useState(projects[0]?.id ?? '');
  const [repositoryId, setRepositoryId] = useState('');
  const [priority, setPriority] = useState<TaskPriority>('medium');
  const [status, setStatus] = useState<TaskStatus>('todo');
  const [assigneeUserId, setAssigneeUserId] = useState('');
  const [assigneeAgentId, setAssigneeAgentId] = useState('');
  const [dueDate, setDueDate] = useState('');
  const [linkedPrUrl, setLinkedPrUrl] = useState('');
  const [blockedReason, setBlockedReason] = useState('');
  const [blockedBy, setBlockedBy] = useState('');
  const [busy, setBusy] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [listLimit, setListLimit] = useState(15);

  const projectScoped = useMemo(
    () => tasks.filter((t) => projectFilter === 'all' || t.projectId === projectFilter),
    [tasks, projectFilter],
  );

  const filtered = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return projectScoped.filter((t) => {
      if (viewTab === 'my_work' && !(t.assigneeUserId === currentUser.id && t.status !== 'done')) return false;
      if (viewTab === 'blocked' && t.status !== 'blocked') return false;
      if (viewTab === 'completed' && t.status !== 'done') return false;
      if (!q) return true;
      return `${t.key} ${t.title} ${t.description ?? ''} ${t.priority} ${t.status}`.toLowerCase().includes(q);
    });
  }, [projectScoped, viewTab, currentUser.id, searchQuery]);

  const listSlice = sliceWithShowMore(filtered, listLimit);
  const activeTask = tasks.find((t) => t.id === selectedTaskId) ?? null;

  function projectName(id: string): string {
    return projects.find((p) => p.id === id)?.key ?? id;
  }

  function repositoryName(id?: string): string | undefined {
    if (!id) return undefined;
    return repositories.find((r) => r.id === id)?.fullName;
  }

  function userName(id?: string): string {
    if (!id) return 'Unassigned';
    return members.find((m) => m.id === id)?.name ?? id;
  }

  async function handleCreate(e: FormEvent): Promise<void> {
    e.preventDefault();
    const targetProj = projectId || projects[0]?.id;
    if (!targetProj) {
      onToast('Create a project first');
      return;
    }
    setBusy(true);
    try {
      const { task } = await api.createTask({
        title,
        description,
        projectId: targetProj,
        repositoryId: repositoryId || undefined,
        priority,
        status,
        assigneeUserId: assigneeUserId || undefined,
        assigneeAgentId: assigneeAgentId || undefined,
        dueDate: dueDate || undefined,
        linkedPrUrl: linkedPrUrl || undefined,
        blockedReason: status === 'blocked' ? blockedReason : undefined,
        blockedBy: status === 'blocked' ? blockedBy : undefined,
      });
      setTitle('');
      setDescription('');
      setLinkedPrUrl('');
      setBlockedReason('');
      setBlockedBy('');
      setShowCreate(false);
      setSelectedTaskId(task.id);
      await onRefresh();
      onToast(`Created task ${task.key}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to create task');
    } finally {
      setBusy(false);
    }
  }

  async function handleStatusChange(taskId: string, nextStatus: TaskStatus): Promise<void> {
    try {
      await api.updateTask(taskId, { status: nextStatus });
      await onRefresh();
      onToast(`Task moved to ${STATUS_LABELS[nextStatus]}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to update task');
    }
  }

  const inspectorPanel = activeTask ? (
    <div className="cc-panel">
      <div className="cc-panel-head">
        <h2 className="cc-panel-title">{activeTask.key} Details</h2>
      </div>
      <div className="cc-panel-body">
        <TaskInspector
          key={activeTask.id}
          task={activeTask}
          projectName={projectName(activeTask.projectId)}
          projects={projects}
          repositories={repositories}
          repositoryName={repositoryName(activeTask.repositoryId)}
          members={members}
          agents={agents}
          onRefresh={onRefresh}
          onToast={onToast}
          onDeleted={() => setSelectedTaskId(null)}
        />
      </div>
    </div>
  ) : (
    <div className="cc-panel">
      <div className="cc-panel-head">
        <h2 className="cc-panel-title">Task Inspector</h2>
      </div>
      <div className="cc-empty">Select a task to edit its fields, attach evidence, or open its pull request.</div>
    </div>
  );

  return (
    <div className="kp-view-page">
      {!hideHeader ? (
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Tasks</h1>
            <p className="kp-view-subtitle">
              Engineering backlog, human and agent assignment, linked pull requests, and verification evidence.
            </p>
          </div>
          <div className="kp-view-actions">
            <select
              aria-label="Filter by project"
              className="cc-select"
              style={{ width: 176 }}
              value={projectFilter}
              onChange={(e) => setProjectFilter(e.target.value)}
            >
              <option value="all">All Projects</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>{p.key} · {p.name}</option>
              ))}
            </select>
            <button type="button" className="cc-btn cc-btn-primary" onClick={() => setShowCreate(true)}>
              <Plus size={14} aria-hidden="true" />
              <span>New Task</span>
            </button>
          </div>
        </header>
      ) : (
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap' }}>
          <select
            aria-label="Filter by project"
            className="cc-select"
            style={{ width: 176 }}
            value={projectFilter}
            onChange={(e) => setProjectFilter(e.target.value)}
          >
            <option value="all">All Projects</option>
            {projects.map((p) => (
              <option key={p.id} value={p.id}>{p.key} · {p.name}</option>
            ))}
          </select>
          <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={() => setShowCreate(true)}>
            <Plus size={14} aria-hidden="true" />
            <span>New Task</span>
          </button>
        </div>
      )}

      <div className="kp-view-toolbar">
        <label className="kp-search-field">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            aria-label="Search tasks"
            placeholder="Search tasks by key, title, priority, or status..."
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
          />
        </label>
        <FilterChipBar
          label="Task views"
          activeId={viewTab}
          onChange={(id) => setViewTab(id as ViewTab)}
          chips={[
            { id: 'list', label: 'List', count: projectScoped.length },
            { id: 'tree', label: 'Tree', count: projectScoped.length },
            { id: 'my_work', label: 'My work', count: projectScoped.filter((t) => t.assigneeUserId === currentUser.id && t.status !== 'done').length },
            { id: 'blocked', label: 'Blocked', count: projectScoped.filter((t) => t.status === 'blocked').length },
            { id: 'completed', label: 'Completed', count: projectScoped.filter((t) => t.status === 'done').length },
          ]}
        />
      </div>

      <SideSheet
        open={showCreate}
        title="New Task"
        subtitle="Track scope, assignees, pull requests, and verification criteria."
        onClose={() => setShowCreate(false)}
      >
        <form onSubmit={handleCreate} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-create-title">Task Title</label>
            <input id="task-create-title" className="cc-input" placeholder="Implement webhook signature verification" value={title} onChange={(e) => setTitle(e.target.value)} required autoFocus />
          </div>
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-create-project">Project</label>
            <select id="task-create-project" className="cc-select" value={projectId || projects[0]?.id || ''} onChange={(e) => setProjectId(e.target.value)} required>
              {projects.length === 0 && <option value="">Create a project first</option>}
              {projects.map((p) => (
                <option key={p.id} value={p.id}>{p.key} · {p.name}</option>
              ))}
            </select>
          </div>
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-create-description">Description &amp; Acceptance Criteria</label>
            <textarea id="task-create-description" className="cc-textarea" value={description} onChange={(e) => setDescription(e.target.value)} placeholder="Technical scope, verification steps, and rollback criteria" />
          </div>
          <div className="cc-field">
            <label className="cc-label" htmlFor="task-create-repository">Repository (optional)</label>
            <select id="task-create-repository" className="cc-select" value={repositoryId} onChange={(e) => setRepositoryId(e.target.value)}>
              <option value="">None</option>
              {repositories.map((r) => (
                <option key={r.id} value={r.id}>{r.fullName}</option>
              ))}
            </select>
          </div>
          <div className="cc-grid-2">
            <div className="cc-field">
              <label className="cc-label" htmlFor="task-create-priority">Priority</label>
              <select id="task-create-priority" className="cc-select" value={priority} onChange={(e) => setPriority(e.target.value as TaskPriority)}>
                {PRIORITIES.map((p) => (
                  <option key={p} value={p}>{p}</option>
                ))}
              </select>
            </div>
            <div className="cc-field">
              <label className="cc-label" htmlFor="task-create-status">Status</label>
              <select id="task-create-status" className="cc-select" value={status} onChange={(e) => setStatus(e.target.value as TaskStatus)}>
                {STATUSES.map((s) => (
                  <option key={s} value={s}>{STATUS_LABELS[s]}</option>
                ))}
              </select>
            </div>
          </div>
          <div className="cc-grid-2">
            <div className="cc-field">
              <label className="cc-label" htmlFor="task-create-human">Human Assignee</label>
              <select id="task-create-human" className="cc-select" value={assigneeUserId} onChange={(e) => setAssigneeUserId(e.target.value)}>
                <option value="">Unassigned</option>
                {members.map((m) => (
                  <option key={m.id} value={m.id}>{m.name} ({m.role})</option>
                ))}
              </select>
            </div>
            <div className="cc-field">
              <label className="cc-label" htmlFor="task-create-agent">Assigned AI Agent</label>
              <select id="task-create-agent" className="cc-select" value={assigneeAgentId} onChange={(e) => setAssigneeAgentId(e.target.value)}>
                <option value="">None</option>
                {agents.map((a) => (
                  <option key={a.id} value={a.id}>{a.name} ({a.provider})</option>
                ))}
              </select>
            </div>
          </div>
          <div className="cc-grid-2">
            <div className="cc-field">
              <label className="cc-label" htmlFor="task-create-due">Due Date</label>
              <input id="task-create-due" type="date" className="cc-input" value={dueDate} onChange={(e) => setDueDate(e.target.value)} />
            </div>
            <div className="cc-field">
              <label className="cc-label" htmlFor="task-create-pr">Linked Pull Request URL</label>
              <input id="task-create-pr" type="url" className="cc-input" placeholder="https://github.com/org/repo/pull/42" value={linkedPrUrl} onChange={(e) => setLinkedPrUrl(e.target.value)} />
            </div>
          </div>
          {status === 'blocked' && (
            <div className="cc-grid-2">
              <div className="cc-field">
                <label className="cc-label" htmlFor="task-create-blocked-reason">Blocked Reason</label>
                <input id="task-create-blocked-reason" className="cc-input" value={blockedReason} onChange={(e) => setBlockedReason(e.target.value)} placeholder="Waiting on staging DB migration" />
              </div>
              <div className="cc-field">
                <label className="cc-label" htmlFor="task-create-blocked-by">Blocked By</label>
                <input id="task-create-blocked-by" className="cc-input" value={blockedBy} onChange={(e) => setBlockedBy(e.target.value)} placeholder="Infra Security" />
              </div>
            </div>
          )}
          <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
            <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || projects.length === 0}>Create Task</button>
            <button type="button" className="cc-btn" onClick={() => setShowCreate(false)}>Cancel</button>
          </div>
        </form>
      </SideSheet>

      {viewTab === 'tree' ? (
        <div className={activeTask ? 'cc-grid-main-side' : undefined}>
          <TaskTreeBoard
            tasks={filtered}
            projects={projects}
            repositories={repositories}
            agents={agents}
            initialFilter={treeFilter}
            onToast={onToast}
            onWorkspaceCreated={onRefresh}
            onMove={handleStatusChange}
            onAssign={async (taskId, agentId) => {
              try {
                await api.updateTask(taskId, { assigneeAgentId: agentId });
                await onRefresh();
                onToast(agentId ? 'Task assigned' : 'Task unassigned');
              } catch (err) {
                onToast(err instanceof Error ? err.message : 'Failed to assign task');
              }
            }}
            onOpen={(taskId) => setSelectedTaskId(taskId)}
          />
          {activeTask && inspectorPanel}
        </div>
      ) : (
        <div className="cc-grid-main-side">
          <div className="cc-panel">
            <div className="cc-panel-head">
              <h2 className="cc-panel-title">Tasks ({filtered.length})</h2>
            </div>
            {listSlice.visible.length === 0 ? (
              <EmptyStateCard
                title="No tasks in this view"
                description="Create an engineering task to track deliverables, blockers, linked PRs, and agent runs."
                actionLabel="New Task"
                onAction={() => setShowCreate(true)}
              />
            ) : (
              <>
                <div className="kp-table-wrap">
                  <table className="cc-table">
                    <thead>
                      <tr>
                        <th>Key</th>
                        <th>Title</th>
                        <th>Status</th>
                        <th>Priority</th>
                        <th>Assignee</th>
                        <th>Due</th>
                      </tr>
                    </thead>
                    <tbody>
                      {listSlice.visible.map((t) => (
                        <tr
                          key={t.id}
                          onClick={() => setSelectedTaskId(t.id)}
                          style={{ cursor: 'pointer', background: activeTask?.id === t.id ? 'var(--cc-accent-subtle)' : undefined }}
                        >
                          <td data-label="Key" className="cc-mono" style={{ fontWeight: 600 }}>{t.key}</td>
                          <td data-label="Title">
                            <div style={{ fontWeight: 500 }}>{t.title}</div>
                            {t.status === 'blocked' && t.blockedReason && (
                              <div className="cc-row-meta" style={{ color: 'var(--cc-warn)' }}>Blocked: {t.blockedReason}</div>
                            )}
                          </td>
                          <td data-label="Status" onClick={(e) => e.stopPropagation()}>
                            <span className="kp-task-status-cell">
                              <AttentionGlyph state={taskAttention(t.status)} />
                              <select
                                aria-label={`Status for ${t.key}`}
                                className="cc-select"
                                style={{ padding: '4px 8px', fontSize: 'var(--cc-fs-xs)' }}
                                value={t.status}
                                onChange={(e) => void handleStatusChange(t.id, e.target.value as TaskStatus)}
                              >
                                {STATUSES.map((s) => (
                                  <option key={s} value={s}>{STATUS_LABELS[s]}</option>
                                ))}
                              </select>
                            </span>
                          </td>
                          <td data-label="Priority">
                            <span className={`cc-status ${t.priority === 'critical' ? 'danger' : t.priority === 'high' ? 'warn' : ''}`}>
                              <span className="cc-status-dot" aria-hidden="true" />
                              {t.priority}
                            </span>
                          </td>
                          <td data-label="Assignee">{userName(t.assigneeUserId)}</td>
                          <td data-label="Due" className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)' }}>{t.dueDate || 'None'}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
                <ListShowMore
                  remaining={listSlice.remaining}
                  total={listSlice.total}
                  onShowMore={() => setListLimit((n) => n + 15)}
                />
              </>
            )}
          </div>
          {inspectorPanel}
        </div>
      )}
      <HandoffsPanel projects={projects} projectFilter={projectFilter} tasks={tasks} onToast={onToast} />
    </div>
  );
}
