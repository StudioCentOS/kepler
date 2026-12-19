// One card of the board: everything about it is edited, split into sub-cards or deleted here.
import { useEffect, useRef, useState, type FormEvent, type ReactElement } from 'react';
import { Trash2, Unlink, X } from 'lucide-react';
import type { Agent, Goal, HerdrSession, Project, Repository, Task, TaskPriority, TaskStatus, UserPublic } from '../../../../shared/commandCenter';
import { BOARD_COLUMNS } from '../hyperBoard';
import { buildForest, canMoveUnder, descendants, progressOf } from '../taskHierarchy';
import { TaskStatusBadge } from './AttentionBadge';
import { TaskWorkspaceAction } from './TaskWorkspaceAction';

export type CardPatch = Partial<
  Pick<
    Task,
    | 'title'
    | 'description'
    | 'status'
    | 'priority'
    | 'assigneeAgentId'
    | 'assigneeUserId'
    | 'dueDate'
    | 'linkedPrUrl'
    | 'blockedReason'
    | 'blockedBy'
    | 'dependencyTaskIds'
  >
> & {
  /** The goal to link, or '' to take the card out of its goal. */
  goalId?: string;
};

const PRIORITIES: readonly TaskPriority[] = ['low', 'medium', 'high', 'critical'];

interface Props {
  task: Task;
  tasks: Task[];
  /** Goals of the card's project, for the goal field. */
  goals?: Goal[];
  agents: Agent[];
  members: UserPublic[];
  projects?: Project[];
  repositories?: Repository[];
  projectName: string;
  age: (from: string) => string;
  onUpdate: (taskId: string, patch: CardPatch) => Promise<void>;
  onDelete: (taskId: string) => Promise<void>;
  onSplit: (parent: Task, title: string) => Promise<void>;
  /** Moves the card under another one (or to the top level with undefined). Without it the Parent field is hidden. */
  onReparent?: (taskId: string, parentId: string | undefined) => Promise<void>;
  onOpen: (taskId: string) => void;
  onOpenSession?: (session: HerdrSession) => void;
  onWorkspaceCreated?: () => void | Promise<void>;
  onToast?: (msg: string) => void;
  onClose: () => void;
}

export function CardDrawer({
  task,
  tasks,
  goals = [],
  agents,
  members,
  projects = [],
  repositories = [],
  projectName,
  age,
  onUpdate,
  onDelete,
  onSplit,
  onReparent,
  onOpen,
  onOpenSession,
  onWorkspaceCreated,
  onToast,
  onClose,
}: Props): ReactElement {
  const [title, setTitle] = useState(task.title);
  const [description, setDescription] = useState(task.description);
  const [linkedPrUrl, setLinkedPrUrl] = useState(task.linkedPrUrl ?? '');
  const [blockedReason, setBlockedReason] = useState(task.blockedReason ?? '');
  const [blockedBy, setBlockedBy] = useState(task.blockedBy ?? '');
  const [sub, setSub] = useState('');
  const [sure, setSure] = useState(false);
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const live = useRef(true);

  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  // Only another card resets what is being typed: a refresh of the same one must not.
  useEffect(() => {
    setTitle(task.title);
    setDescription(task.description);
    setLinkedPrUrl(task.linkedPrUrl ?? '');
    setBlockedReason(task.blockedReason ?? '');
    setBlockedBy(task.blockedBy ?? '');
    setSub('');
    setSure(false);
    setError('');
    setSaving(false);
    setSaved(false);
  }, [task.id]); // eslint-disable-line react-hooks/exhaustive-deps

  const attempt = (work: Promise<void>): void => {
    setError('');
    setSaving(true);
    setSaved(false);
    work.then(
      () => {
        if (!live.current) return;
        setSaving(false);
        setSaved(true);
      },
      (e: unknown) => {
        if (!live.current) return;
        setSaving(false);
        setError(e instanceof Error ? e.message : 'The change was not saved.');
      },
    );
  };
  const save = (patch: CardPatch): void => attempt(onUpdate(task.id, patch));
  const saveTitle = (): void => {
    if (title.trim().length < 2) setTitle(task.title);
    else if (title.trim() !== task.title) save({ title: title.trim() });
  };
  const savePr = (): void => {
    const next = linkedPrUrl.trim();
    if (next !== (task.linkedPrUrl ?? '')) save({ linkedPrUrl: next });
  };
  const saveBlockedReason = (): void => {
    const next = blockedReason.trim();
    if (next !== (task.blockedReason ?? '')) save({ blockedReason: next });
  };
  const saveBlockedBy = (): void => {
    const next = blockedBy.trim();
    if (next !== (task.blockedBy ?? '')) save({ blockedBy: next });
  };
  const forest = buildForest(tasks.filter((t) => t.projectId === task.projectId));
  const node = forest.byId.get(task.id);
  const children = (node?.children ?? []).map((child) => child.task);
  const below = node ? descendants(node).length : 0;
  const progress = node ? progressOf(node) : null;
  const parentChoices = tasks
    .filter((t) => t.projectId === task.projectId && t.id !== task.id && canMoveUnder(forest, task.id, t.id))
    .sort((a, b) => a.key.localeCompare(b.key, undefined, { numeric: true }));
  const split = (e: FormEvent): void => {
    e.preventDefault();
    if (sub.trim().length < 2) return;
    attempt(onSplit(task, sub.trim()));
    setSub('');
  };

  return (
    <aside className="kp-hb-detail" aria-label={`${task.key} details`} onKeyDown={(e) => {
        if (e.key !== 'Escape') return;
        // Closing unmounts the field before the browser blurs it, so what was typed would be lost.
        // Blurring first runs the same save a click away would.
        if (e.target instanceof HTMLElement) e.target.blur();
        onClose();
      }}>
      <header>
        <span className="kp-hb-key">{task.key}</span>
        <span className="kp-hb-tag">{projectName}</span>
        <button type="button" aria-label="Close details" onClick={onClose}>
          <X size={15} aria-hidden="true" />
        </button>
      </header>
      <div className="kp-hb-detail-actions">
        <TaskStatusBadge status={task.status} showAttention />
        <TaskWorkspaceAction
          task={task}
          projects={projects}
          repositories={repositories}
          onOpenSession={onOpenSession}
          onCreated={onWorkspaceCreated}
          onToast={onToast}
        />
      </div>
      {error && <p className="kp-hb-note is-bad" role="alert">{error}</p>}
      <p className="kp-hb-feedback" role="status" aria-live="polite">
        {saving ? 'Saving…' : saved ? 'Saved' : ''}
      </p>
      <input
        className="cc-input"
        aria-label="Title"
        maxLength={200}
        value={title}
        onChange={(e) => setTitle(e.target.value)}
        onBlur={saveTitle}
        onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
      />
      <textarea
        className="cc-textarea"
        aria-label="Description"
        placeholder="What has to be done, and how to tell it is done."
        rows={5}
        maxLength={4000}
        value={description}
        onChange={(e) => setDescription(e.target.value)}
        onBlur={() => description !== task.description && save({ description })}
      />
      <div className="kp-hb-fields">
        <label>
          Status
          <select className="cc-input" aria-label="Status" value={task.status} onChange={(e) => save({ status: e.target.value as TaskStatus })}>
            {BOARD_COLUMNS.map((column) => (
              <option key={column.status} value={column.status}>{column.label}</option>
            ))}
          </select>
        </label>
        <label>
          Priority
          <select className="cc-input" aria-label="Priority" value={task.priority} onChange={(e) => save({ priority: e.target.value as TaskPriority })}>
            {PRIORITIES.map((priority) => (
              <option key={priority} value={priority}>{priority}</option>
            ))}
          </select>
        </label>
        {onReparent && (
          <label>
            Parent
            <select className="cc-input" aria-label="Parent" value={task.parentId ?? ''} onChange={(e) => attempt(onReparent(task.id, e.target.value || undefined))}>
              <option value="">None (top level)</option>
              {parentChoices.map((choice) => (
                <option key={choice.id} value={choice.id}>{choice.key} {choice.title}</option>
              ))}
            </select>
          </label>
        )}
        {goals.length > 0 && (
          <label>
            Goal
            <select className="cc-input" aria-label="Goal" value={task.goalId ?? ''} onChange={(e) => save({ goalId: e.target.value })}>
              <option value="">No goal</option>
              {goals.map((goal) => (
                <option key={goal.id} value={goal.id}>{goal.title}</option>
              ))}
            </select>
          </label>
        )}
        <label>
          Human
          <select className="cc-input" aria-label="Human assignee" value={task.assigneeUserId ?? ''} onChange={(e) => save({ assigneeUserId: e.target.value })}>
            <option value="">Unassigned</option>
            {members.map((member) => (
              <option key={member.id} value={member.id}>{member.name}</option>
            ))}
          </select>
        </label>
        <label>
          Agent
          <select className="cc-input" aria-label="Agent" value={task.assigneeAgentId ?? ''} onChange={(e) => save({ assigneeAgentId: e.target.value })}>
            <option value="">Nobody</option>
            {agents.map((agent) => (
              <option key={agent.id} value={agent.id}>{agent.name}</option>
            ))}
          </select>
        </label>
        <label>
          Due
          <input className="cc-input" aria-label="Due" type="date" value={task.dueDate?.slice(0, 10) ?? ''} onChange={(e) => save({ dueDate: e.target.value })} />
        </label>
        <label>
          Pull request
          <input
            className="cc-input"
            aria-label="Linked pull request URL"
            type="url"
            placeholder="https://…/pull/42"
            value={linkedPrUrl}
            onChange={(e) => setLinkedPrUrl(e.target.value)}
            onBlur={savePr}
            onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
          />
        </label>
      </div>
      {task.status === 'blocked' && (
        <div className="kp-hb-fields">
          <label>
            Blocked reason
            <input
              className="cc-input"
              aria-label="Blocked reason"
              maxLength={400}
              value={blockedReason}
              onChange={(e) => setBlockedReason(e.target.value)}
              onBlur={saveBlockedReason}
              onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
            />
          </label>
          <label>
            Blocked by
            <input
              className="cc-input"
              aria-label="Blocked by"
              maxLength={120}
              value={blockedBy}
              onChange={(e) => setBlockedBy(e.target.value)}
              onBlur={saveBlockedBy}
              onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
            />
          </label>
        </div>
      )}

      <h4>Sub-cards {progress && `${progress.done}/${progress.total}`}</h4>
      <ul className="kp-hb-subs">
        {children.map((child) => (
          <li key={child.id} className={child.status === 'done' ? 'is-done' : ''}>
            <button type="button" onClick={() => onOpen(child.id)}>
              <b>{child.key}</b> {child.title}
            </button>
            <button
              type="button"
              aria-label={`Unlink ${child.key}`}
              title="Take out of this card (moves it to the top level)"
              disabled={!onReparent}
              onClick={() => onReparent && attempt(onReparent(child.id, undefined))}
            >
              <Unlink size={13} aria-hidden="true" />
            </button>
          </li>
        ))}
      </ul>
      <form className="kp-hb-add" onSubmit={split}>
        <input className="cc-input" aria-label="New sub-card title" placeholder="Add a sub-card" value={sub} onChange={(e) => setSub(e.target.value)} />
      </form>

      <h4>History</h4>
      <ol>
        {[...task.events].reverse().map((event) => (
          <li key={event.id}>
            <span>{event.summary}</span>
            <small>{event.actor} · {age(event.timestamp)} ago</small>
          </li>
        ))}
      </ol>
      <button
        type="button"
        className="kp-hb-btn kp-hb-delete"
        onClick={() => (sure ? attempt(onDelete(task.id).then(onClose)) : setSure(true))}
        onBlur={() => setSure(false)}
      >
        <Trash2 size={14} aria-hidden="true" /> {sure ? `Delete ${task.key}${below > 0 ? ` and its ${below} sub-card${below === 1 ? '' : 's'}` : ''} for good?` : 'Delete card'}
      </button>
    </aside>
  );
}
