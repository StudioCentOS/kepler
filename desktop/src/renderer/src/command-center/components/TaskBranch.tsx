// A branch of the task tree: the same rows inside a board card and in the full tree view.
// A row has its own status, priority and assignee; a parent shows the progress of its leaves.
import { ChevronDown, ChevronRight, Flag, Focus, Plus, Trash2 } from 'lucide-react';
import { useState, type DragEvent, type FormEvent, type ReactElement } from 'react';
import type { Agent, Task, TaskStatus } from '../../../../shared/commandCenter';
import { BOARD_COLUMNS } from '../hyperBoard';
import { isLate, progressOf, zoneAt, type DropZone, type TreeNode } from '../taskHierarchy';
import { AgentFace } from './AgentFace';

export interface BranchCtx {
  /** `card` is the compact list inside a board card; `tree` is the explorer with every control. */
  mode: 'card' | 'tree';
  open: ReadonlySet<string>;
  toggle: (id: string) => void;
  /** The ids a filter leaves visible, or null when nothing is filtered. */
  visible: ReadonlySet<string> | null;
  agents: readonly Agent[];
  today: string;
  openTask: (id: string) => void;
  setStatus: (id: string, status: TaskStatus) => void;
  addChild: (parentId: string, title: string) => void;
  addingId: string | null;
  setAddingId: (id: string | null) => void;
  rename?: (id: string, title: string) => void;
  remove?: (node: TreeNode) => void;
  focus?: (id: string) => void;
  dnd?: {
    dragId: string | null;
    hint: { id: string; zone: DropZone } | null;
    start: (id: string) => void;
    over: (node: TreeNode, zone: DropZone) => void;
    drop: (node: TreeNode, zone: DropZone) => void;
    end: () => void;
  };
}

/** The field that adds a sub-task under `parent`; it stays open for the next one. */
export function ChildForm({ parent, ctx }: { parent: Pick<Task, 'id' | 'key'>; ctx: Pick<BranchCtx, 'addChild' | 'setAddingId'> }): ReactElement {
  const submit = (e: FormEvent<HTMLFormElement>): void => {
    e.preventDefault();
    const input = e.currentTarget.elements.namedItem('child') as HTMLInputElement;
    const title = input.value.trim();
    if (title.length < 2) return;
    input.value = '';
    ctx.addChild(parent.id, title);
  };
  return (
    <form className="kp-tn-add" onSubmit={submit}>
      <input
        name="child"
        className="cc-input"
        aria-label={`New sub-task of ${parent.key}`}
        placeholder="Sub-task, then Enter"
        autoFocus
        onKeyDown={(e) => e.key === 'Escape' && ctx.setAddingId(null)}
      />
    </form>
  );
}

export function TaskBranch({ nodes, ctx, depth = 0 }: { nodes: readonly TreeNode[]; ctx: BranchCtx; depth?: number }): ReactElement | null {
  const shown = ctx.visible ? nodes.filter((node) => ctx.visible!.has(node.task.id)) : nodes;
  if (shown.length === 0) return null;
  return (
    <ul role={depth === 0 ? 'tree' : 'group'} className={`kp-tn-list is-${ctx.mode}${depth >= 3 ? ' is-deep' : ''}`}>
      {shown.map((node) => (
        <TaskRow key={node.task.id} node={node} ctx={ctx} depth={depth} />
      ))}
    </ul>
  );
}

function TaskRow({ node, ctx, depth }: { node: TreeNode; ctx: BranchCtx; depth: number }): ReactElement {
  const { task } = node;
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState('');
  const visibleKids = ctx.visible ? node.children.filter((child) => ctx.visible!.has(child.task.id)) : node.children;
  const filtering = ctx.visible !== null;
  const expanded = visibleKids.length > 0 && (filtering || ctx.open.has(task.id));
  const progress = progressOf(node);
  const agent = ctx.agents.find((a) => a.id === task.assigneeAgentId);
  const urgent = task.priority === 'critical' || task.priority === 'high';
  const late = isLate(task, ctx.today);
  const tree = ctx.mode === 'tree';
  const dnd = ctx.dnd;
  const hint = dnd?.hint?.id === task.id ? dnd.hint.zone : null;

  const dragOver = (e: DragEvent<HTMLDivElement>): void => {
    if (!dnd?.dragId) return;
    e.preventDefault();
    const box = e.currentTarget.getBoundingClientRect();
    dnd.over(node, zoneAt(e.clientY - box.top, box.height));
  };
  const drop = (e: DragEvent<HTMLDivElement>): void => {
    if (!dnd?.dragId) return;
    e.preventDefault();
    e.stopPropagation();
    const box = e.currentTarget.getBoundingClientRect();
    dnd.drop(node, zoneAt(e.clientY - box.top, box.height));
  };
  const saveName = (): void => {
    const next = (editing ?? '').trim();
    setEditing(null);
    if (next.length >= 2 && next !== task.title) ctx.rename?.(task.id, next);
  };

  return (
    <li role="treeitem" aria-level={depth + 1} aria-expanded={visibleKids.length ? expanded : undefined} aria-selected={false} className="kp-tn-item">
      <div
        className={`kp-tn-row${hint ? ` is-drop-${hint}` : ''}${dnd?.dragId === task.id ? ' is-dragged' : ''}`}
        draggable={tree && editing === null}
        onDragStart={(e) => {
          if (!dnd) return;
          e.dataTransfer.setData('text/plain', task.id);
          e.dataTransfer.effectAllowed = 'move';
          dnd.start(task.id);
        }}
        onDragEnd={() => dnd?.end()}
        onDragOver={dragOver}
        onDrop={drop}
      >
        {node.children.length > 0 ? (
          <button
            type="button"
            className="kp-tn-chevron"
            aria-label={`${expanded ? 'Collapse' : 'Expand'} ${task.key}`}
            aria-expanded={expanded}
            disabled={filtering}
            onClick={() => ctx.toggle(task.id)}
          >
            {expanded ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
          </button>
        ) : (
          <span className="kp-tn-gap" aria-hidden="true" />
        )}
        <span className="kp-tn-status" data-status={task.status}>
          <i aria-hidden="true" />
          <select aria-label={`Status of ${task.key}`} value={task.status} onChange={(e) => ctx.setStatus(task.id, e.target.value as TaskStatus)}>
            {BOARD_COLUMNS.map((column) => (
              <option key={column.status} value={column.status}>{column.label}</option>
            ))}
          </select>
        </span>
        {tree && <span className="kp-tn-key">{task.key}</span>}
        {editing !== null ? (
          <input
            className="cc-input kp-tn-edit"
            aria-label={`Rename ${task.key}`}
            value={editing}
            autoFocus
            onChange={(e) => setEditing(e.target.value)}
            onBlur={saveName}
            onKeyDown={(e) => {
              if (e.key === 'Enter') saveName();
              if (e.key === 'Escape') setEditing(null);
            }}
          />
        ) : (
          <button
            type="button"
            className={`kp-tn-title${task.status === 'done' ? ' is-done' : ''}`}
            title={tree && ctx.rename ? 'Open. Double-click or F2 to rename.' : 'Open'}
            onClick={() => ctx.openTask(task.id)}
            onDoubleClick={() => tree && ctx.rename && setEditing(task.title)}
            onKeyDown={(e) => e.key === 'F2' && tree && ctx.rename && setEditing(task.title)}
          >
            {task.title}
          </button>
        )}
        {urgent && (
          <span className={`kp-hb-prio is-${task.priority}`} title={`${task.priority} priority`}>
            <Flag size={11} aria-hidden="true" />
            {tree ? (task.priority === 'critical' ? 'Critical' : 'High') : <span className="kp-sr-only">{task.priority}</span>}
          </span>
        )}
        {late && <span className="kp-tn-late" title={`Due ${task.dueDate}`}>Late</span>}
        {progress && (
          <span className="kp-tn-progress" role="img" aria-label={`${progress.done} of ${progress.total} done`}>
            <span className="kp-tn-bar"><i style={{ width: `${progress.percent}%` }} /></span>
            {progress.done}/{progress.total}
          </span>
        )}
        {tree && <span className="kp-tn-state">{BOARD_COLUMNS.find((column) => column.status === task.status)?.label}</span>}
        {agent && <AgentFace id={agent.id} name={agent.name} status="idle" size={18} paused />}
        <span className="kp-tn-actions">
          <button type="button" aria-label={`Add a sub-task to ${task.key}`} title="Add a sub-task" onClick={() => ctx.setAddingId(ctx.addingId === task.id ? null : task.id)}>
            <Plus size={13} aria-hidden="true" />
          </button>
          {tree && ctx.focus && node.children.length > 0 && (
            <button type="button" aria-label={`Focus on ${task.key}`} title="Focus on this branch" onClick={() => ctx.focus?.(task.id)}>
              <Focus size={13} aria-hidden="true" />
            </button>
          )}
          {tree && ctx.remove && (
            <button type="button" aria-label={`Delete ${task.key}`} title="Delete" onClick={() => ctx.remove?.(node)}>
              <Trash2 size={13} aria-hidden="true" />
            </button>
          )}
        </span>
      </div>
      {ctx.addingId === task.id && <ChildForm parent={task} ctx={ctx} />}
      {expanded && <TaskBranch nodes={node.children} ctx={ctx} depth={depth + 1} />}
    </li>
  );
}
