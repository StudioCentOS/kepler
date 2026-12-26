import { BorderBeam } from 'border-beam';
import { ChevronDown, ChevronLeft, ChevronRight, Flag, Focus, Folder, FolderOpen, ListFilter, ListPlus, NotebookText, Plus } from 'lucide-react';
import { lazy, Suspense, useCallback, useEffect, useMemo, useState, type CSSProperties, type ReactElement } from 'react';
import { ThinkingOrb } from 'thinking-orbs';
import { useTabState } from '../tabMemory';
import type { Agent, Goal, HerdrSession, Project, Repository, Task, TaskStatus, UserPublic } from '../../../../shared/commandCenter';
import { taskStatusLabel } from '../agentStatus';
import { AgentFace } from '../components/AgentFace';
import { CardDrawer, type CardPatch } from '../components/CardDrawer';
import { AnchoredMenu } from '../components/AnchoredMenu';
import { EveryProject } from '../components/EveryProject';
import type { NeedsYouEntry } from '../needsYou';
import { ListImport } from '../components/ListImport';
import { RoadmapPage } from './RoadmapPage';
import { GoalsStrip, type GoalPatch } from '../components/GoalsStrip';
import { ChildForm, TaskBranch, type BranchCtx } from '../components/TaskBranch';
import { BOARD_COLUMNS, boardColumnWidths, buildLanes, cardNote, emptyLane, filterBoard, liveGroups, nextStatus, type LaneBy } from '../hyperBoard';
import {
  ancestorsOf, buildForest, canMoveUnder, deleteTaskPrompt, descendants, isFiltering, matchesTreeFilter, placementFor, progressOf, visibleIds,
  type DropZone, type Placement, type TreeFilter, type TreeNode,
} from '../taskHierarchy';
import './hyperBoard.css';

const Whiteboard = lazy(() => import('./Whiteboard').then((m) => ({ default: m.Whiteboard })));

interface HyperBoardProps {
  tasks: Task[];
  projects: Project[];
  agents: Agent[];
  members: UserPublic[];
  repositories?: Repository[];
  /** The project chosen in the header: the board belongs to it, as the Brain does. */
  projectId?: string;
  onMove: (taskId: string, status: TaskStatus) => Promise<void>;
  /** Resolves to the new card's id, so it opens ready to be filled in. */
  onCreate: (projectId: string, title: string, parentId?: string, status?: TaskStatus, goalId?: string) => Promise<string>;
  onUpdate: (taskId: string, patch: CardPatch) => Promise<void>;
  onDelete: (taskId: string) => Promise<void>;
  /** Puts a card under another (any depth) or back at the top level, before a sibling. Without it the tree cannot be rearranged. */
  onMoveTask?: (taskId: string, place: Placement) => Promise<void>;
  /** The project's goals; the strip and the goal controls show only when the goal handlers are given. */
  goals?: Goal[];
  onCreateGoal?: (projectId: string, title: string) => Promise<void>;
  onUpdateGoal?: (goalId: string, patch: GoalPatch) => Promise<void>;
  onDeleteGoal?: (goalId: string) => Promise<void>;
  onOpenSession?: (session: HerdrSession) => void;
  onWorkspaceCreated?: () => void | Promise<void>;
  onToast?: (msg: string) => void;
  /** Opens the new project dialog: cards live in a project, so an empty workspace starts there. */
  onNewProject?: () => void;
  /** What needs a yes or a no, over all the projects, and the page that answers it. */
  asks?: NeedsYouEntry[];
  onOpenAsks?: () => void;
  /** Makes a project the one in focus. */
  onOpenProject?: (projectId: string) => void;
  /** The notes of the project in focus. */
  onOpenNotes?: (projectId: string) => void;
}

const LANES: ReadonlyArray<{ id: LaneBy; label: string }> = [
  { id: 'none', label: 'Group: none' },
  { id: 'agent', label: 'Group: agent' },
  { id: 'priority', label: 'Group: priority' },
  { id: 'goal', label: 'Group: goal' },
];

export function elapsed(from: string, now: number): string {
  const seconds = Math.max(0, Math.floor((now - Date.parse(from)) / 1000));
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3600)}h`;
  return `${Math.floor(seconds / 86_400)}d`;
}

/** Ticks only while something runs, so an idle board costs nothing. */
function useNow(running: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    setNow(Date.now());
    if (!running) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [running]);
  return now;
}

const BOARD_VIEWS = ['every', 'roadmap', 'board', 'tree', 'live', 'whiteboard'] as const;
type BoardView = (typeof BOARD_VIEWS)[number];
const isBoardView = (value: unknown): value is BoardView => BOARD_VIEWS.some((view) => view === value);

const EXPANDED_KEY = 'kepler.board.expanded';
function readExpanded(): Set<string> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(EXPANDED_KEY) ?? '[]');
    return new Set(Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === 'string') : []);
  } catch {
    return new Set();
  }
}
function writeExpanded(ids: ReadonlySet<string>): void {
  try {
    localStorage.setItem(EXPANDED_KEY, JSON.stringify([...ids].slice(-500)));
  } catch {
    // A private window may refuse storage: the branches simply open closed next time.
  }
}

/** The ids of every card that has children, for "Expand all". */
function descendantsWithKids(roots: readonly TreeNode[]): string[] {
  return roots.flatMap((node) => (node.children.length > 0 ? [node.task.id, ...descendantsWithKids(node.children)] : []));
}

const FILTERS: ReadonlyArray<{ id: TreeFilter['kind']; label: string }> = [
  { id: 'all', label: 'All tasks' },
  { id: 'open', label: 'Open only' },
  { id: 'blocked', label: 'Blocked only' },
  { id: 'late', label: 'Late only' },
];

const NO_ASKS: NeedsYouEntry[] = [];

export function HyperBoard({ tasks, projects, agents, members, repositories = [], projectId, goals = [], onCreateGoal, onUpdateGoal, onDeleteGoal, onMove, onMoveTask, onCreate, onUpdate, onDelete, onOpenSession, onWorkspaceCreated, onToast, onNewProject, asks = NO_ASKS, onOpenAsks, onOpenProject, onOpenNotes }: HyperBoardProps): ReactElement {
  const [view, setView] = useTabState<BoardView>('board-open', 'every', isBoardView);
  const [filterAnchor, setFilterAnchor] = useState<HTMLElement | null>(null);
  const closeFilter = useCallback(() => setFilterAnchor(null), []);
  const [laneBy, setLaneBy] = useState<LaneBy>('none');
  const [query, setQuery] = useState('');
  const [dragged, setDragged] = useState<string | null>(null);
  const [over, setOver] = useState<string | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [draft, setDraft] = useState('');
  const [listing, setListing] = useState(false);
  const [adding, setAdding] = useState<TaskStatus | null>(null);
  const [quick, setQuick] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [goalId, setGoalId] = useState('');
  const [filter, setFilter] = useState<TreeFilter>({ kind: 'all' });
  const [focusId, setFocusId] = useState<string | null>(null);
  const [addingId, setAddingId] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(readExpanded);
  const [treeDrag, setTreeDrag] = useState<string | null>(null);
  const [hint, setHint] = useState<{ id: string; zone: DropZone } | null>(null);
  useEffect(() => writeExpanded(expanded), [expanded]);

  // The board is the header project's, like the Brain: no second project picker here.
  const project = projectId && projects.some((p) => p.id === projectId) ? projectId : (projects[0]?.id ?? '');

  const projectGoals = useMemo(() => goals.filter((goal) => goal.projectId === project), [goals, project]);
  // A goal that is gone (deleted, or another project's) no longer narrows the board.
  const activeGoal = projectGoals.find((goal) => goal.id === goalId);
  const shown = useMemo(() => filterBoard(tasks, { projectId: project, query, goalId: activeGoal?.id }), [tasks, project, query, activeGoal?.id]);
  const today = useMemo(() => new Date().toLocaleDateString('en-CA'), []);
  const forest = useMemo(() => buildForest(tasks.filter((t) => t.projectId === project)), [tasks, project]);
  const narrowing = isFiltering(filter) || query.trim() !== '' || Boolean(activeGoal);
  // The tasks that match, and the branches leading to them: a filter never flattens the hierarchy.
  const visible = useMemo(() => {
    if (!narrowing) return null;
    const matching = new Set(shown.filter((t) => matchesTreeFilter(t, filter, today)).map((t) => t.id));
    return visibleIds(forest, (t) => matching.has(t.id));
  }, [narrowing, shown, filter, today, forest]);
  const focusNode = focusId ? forest.byId.get(focusId) : undefined;
  const scope = useMemo(
    () => (focusNode ? focusNode.children : forest.roots).filter((node) => !visible || visible.has(node.task.id)),
    [focusNode, forest, visible],
  );
  const built = useMemo(() => buildLanes(scope.map((node) => node.task), laneBy, { agents, projects, goals: projectGoals }), [scope, laneBy, agents, projects, projectGoals]);
  const lanes = built.length > 0 ? built : [emptyLane()];
  const { working: running, waiting } = useMemo(() => liveGroups(shown), [shown]);
  const now = useNow(running.length > 0);
  // These two have rows of every project.
  const everyProject = view === 'every' || view === 'roadmap';
  const projectName = (id: string): string => projects.find((p) => p.id === id)?.name ?? id;
  const open = openId ? tasks.find((t) => t.id === openId) : undefined;

  const attempt = (work: Promise<void>): void => {
    setError(null);
    work.catch((e: unknown) => setError(e instanceof Error ? e.message : 'The change was not saved.'));
  };
  const move = (id: string, status: TaskStatus | null): void => {
    if (status && tasks.find((t) => t.id === id)?.status !== status) attempt(onMove(id, status));
  };
  /** A new card goes under the focused branch when there is one, into the chosen goal when there is one. */
  const make = (title: string, status?: TaskStatus): Promise<string> => {
    const parentId = focusNode?.task.id;
    if (activeGoal) return onCreate(project, title, parentId, status, activeGoal.id);
    if (parentId) return status ? onCreate(project, title, parentId, status) : onCreate(project, title, parentId);
    return status ? onCreate(project, title, undefined, status) : onCreate(project, title);
  };
  const create = (): void => {
    const title = draft.trim();
    if (!title || !project) return;
    setDraft('');
    attempt(make(title).then(setOpenId));
  };
  /** A card typed into a column starts in that column, and the field stays for the next one. */
  const createIn = (status: TaskStatus): void => {
    const title = quick.trim();
    if (!title || !project) return;
    setQuick('');
    attempt(make(title, status).then(() => undefined));
  };

  const toggle = (id: string): void =>
    setExpanded((current) => {
      const next = new Set(current);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const addChild = (parentId: string, title: string): void => {
    const parent = tasks.find((t) => t.id === parentId);
    setExpanded((current) => new Set(current).add(parentId));
    attempt((parent?.goalId ? onCreate(project, title, parentId, undefined, parent.goalId) : onCreate(project, title, parentId)).then(() => undefined));
  };
  const place = (id: string, where: Placement): void => {
    if (onMoveTask) attempt(onMoveTask(id, where));
  };
  const branchCtx = (mode: 'card' | 'tree'): BranchCtx => ({
    mode,
    open: expanded,
    toggle,
    visible,
    agents,
    today,
    openTask: setOpenId,
    setStatus: (id, status) => move(id, status),
    addChild,
    addingId,
    setAddingId,
    focus: setFocusId,
    ...(mode === 'tree'
      ? {
          rename: (id: string, title: string) => attempt(onUpdate(id, { title })),
          remove: (node: TreeNode) => {
            if (window.confirm(deleteTaskPrompt(node.task, descendants(node).length))) attempt(onDelete(node.task.id));
          },
          dnd: onMoveTask
            ? {
                dragId: treeDrag,
                hint,
                start: setTreeDrag,
                over: (node: TreeNode, zone: DropZone) => {
                  const where = placementFor(forest, node, zone);
                  const ok = treeDrag !== null && treeDrag !== node.task.id && canMoveUnder(forest, treeDrag, where.parentId);
                  setHint(ok ? { id: node.task.id, zone } : null);
                },
                drop: (node: TreeNode, zone: DropZone) => {
                  const where = placementFor(forest, node, zone);
                  if (treeDrag && treeDrag !== node.task.id && canMoveUnder(forest, treeDrag, where.parentId)) place(treeDrag, where);
                  setTreeDrag(null);
                  setHint(null);
                },
                end: () => {
                  setTreeDrag(null);
                  setHint(null);
                },
              }
            : undefined,
        }
      : {}),
  });
  const filterValue = filter.agentId ? `agent:${filter.agentId}` : filter.kind;

  const card = (task: Task): ReactElement => {
    const node = forest.byId.get(task.id);
    const kids = node?.children ?? [];
    const kidsOpen = kids.length > 0 && (visible !== null || expanded.has(task.id));
    const progress = node ? progressOf(node) : null;
    const cardCtx = branchCtx('card');
    const agent = agents.find((a) => a.id === task.assigneeAgentId);
    const note = cardNote(task);
    const working = task.status === 'in_progress' && Boolean(task.controlPlaneTaskId);
    const urgent = task.priority === 'critical' || task.priority === 'high';
    const body = (
      <article
        className={`kp-hb-card is-${task.priority}${openId === task.id ? ' is-open' : ''}`}
        draggable
        tabIndex={0}
        aria-label={`${task.key} ${task.title}, ${taskStatusLabel(task.status)}${urgent ? `, ${task.priority} priority` : ''}. Arrow keys move it, Enter opens it.`}
        onDragStart={(e) => {
          e.dataTransfer.setData('text/plain', task.id);
          e.dataTransfer.effectAllowed = 'move';
          setDragged(task.id);
        }}
        onDragEnd={() => {
          setDragged(null);
          setOver(null);
        }}
        onClick={() => setOpenId(task.id)}
        onKeyDown={(e) => {
          if (e.target !== e.currentTarget) return;
          if (e.key === 'Enter') setOpenId(task.id);
          if (e.key === 'ArrowRight') move(task.id, nextStatus(task.status, 1));
          if (e.key === 'ArrowLeft') move(task.id, nextStatus(task.status, -1));
        }}
      >
        <header>
          {kids.length > 0 && (kidsOpen ? <FolderOpen size={14} className="kp-hb-folder" aria-hidden="true" /> : <Folder size={14} className="kp-hb-folder" aria-hidden="true" />)}
          <span className="kp-hb-key">{task.key}</span>
          <span className="kp-hb-age">{elapsed(task.updatedAt, now)}</span>
        </header>
        <p className={`kp-hb-title${kids.length > 0 ? ' is-parent' : ''}`}>{task.title}</p>
        {note && <p className={`kp-hb-note${task.status === 'blocked' ? ' is-bad' : ''}`}>{note}</p>}
        {(kids.length > 0 || addingId === task.id) && (
          // Rows inside the card act on themselves: a click here must not open the card.
          <div className="kp-hb-kids" onClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.stopPropagation()} role="presentation">
            {kids.length > 0 && progress && (
              <button type="button" className="kp-hb-kidstoggle" aria-expanded={kidsOpen} disabled={visible !== null} onClick={() => toggle(task.id)}>
                {kidsOpen ? <ChevronDown size={13} aria-hidden="true" /> : <ChevronRight size={13} aria-hidden="true" />}
                <span>{node ? descendants(node).length : 0} sub-task{node && descendants(node).length === 1 ? '' : 's'}</span>
                <span className="kp-tn-pill">{progress.done}/{progress.total}</span>
                <span className="kp-tn-bar" aria-hidden="true"><i style={{ width: `${progress.percent}%` }} /></span>
              </button>
            )}
            {kidsOpen && <TaskBranch nodes={kids} ctx={cardCtx} depth={0} />}
            {addingId === task.id && <ChildForm parent={task} ctx={cardCtx} />}
          </div>
        )}
        <footer>
          {urgent && (
            <span className={`kp-hb-prio is-${task.priority}`}>
              <Flag size={11} aria-hidden="true" />
              {task.priority === 'critical' ? 'Critical' : 'High'}
            </span>
          )}
          {working && <ThinkingOrb state="working" size={20} theme="auto" aria-hidden="true" />}
          {agent && (
            <>
              <AgentFace id={agent.id} name={agent.name} status={working ? 'running' : 'idle'} size={20} paused={!working} />
              <span className="kp-hb-who">{agent.name}</span>
            </>
          )}
          <span className="kp-hb-tools">
            <button type="button" aria-label={`Add a sub-task to ${task.key}`} title="Add a sub-task" onClick={(e) => { e.stopPropagation(); setAddingId(addingId === task.id ? null : task.id); if (kids.length > 0) setExpanded((c) => new Set(c).add(task.id)); }}>
              <Plus size={13} aria-hidden="true" />
            </button>
            {kids.length > 0 && (
              <button type="button" aria-label={`Open ${task.key} as its own board`} title="Open as its own board" onClick={(e) => { e.stopPropagation(); setFocusId(task.id); }}>
                <Focus size={13} aria-hidden="true" />
              </button>
            )}
          </span>
          <span className="kp-hb-moves">
            <button type="button" aria-label={`Move ${task.key} back`} disabled={!nextStatus(task.status, -1)} onClick={(e) => { e.stopPropagation(); move(task.id, nextStatus(task.status, -1)); }}>
              <ChevronLeft size={13} aria-hidden="true" />
            </button>
            <button type="button" aria-label={`Move ${task.key} forward`} disabled={!nextStatus(task.status, 1)} onClick={(e) => { e.stopPropagation(); move(task.id, nextStatus(task.status, 1)); }}>
              <ChevronRight size={13} aria-hidden="true" />
            </button>
          </span>
        </footer>
      </article>
    );
    return working ? (
      <BorderBeam key={task.id} size="sm" colorVariant="ocean" theme="auto" borderRadius={8}>
        {body}
      </BorderBeam>
    ) : (
      <div key={task.id}>{body}</div>
    );
  };

  /** One row of the Live view: who has it, what it is, how long, and why it waits. */
  const liveRow = (task: Task, waitingOnYou: boolean): ReactElement => {
    const agent = agents.find((a) => a.id === task.assigneeAgentId);
    const automatic = Boolean(task.controlPlaneTaskId);
    const who = agent?.name ?? task.workerName ?? (automatic ? 'Worker' : 'By hand, no agent');
    const why = waitingOnYou ? (task.status === 'blocked' ? (task.blockedReason ?? 'Blocked') : 'Ready for your review') : cardNote(task);
    return (
      <li key={task.id}>
        <button type="button" className="kp-hb-row" onClick={() => setOpenId(task.id)}>
          <AgentFace id={agent?.id ?? task.id} name={who} status={automatic && !waitingOnYou ? 'running' : 'idle'} size={34} paused={!automatic || waitingOnYou} />
          <span className="kp-hb-row-main">
            <span className="kp-hb-row-title">{task.title}</span>
            <span className="kp-hb-row-meta">
              <span className="cc-mono">{task.key}</span> · {who}
              {why && <> · <span className={task.status === 'blocked' ? 'is-bad' : undefined}>{why}</span></>}
            </span>
          </span>
          {automatic && !waitingOnYou && <ThinkingOrb state="working" size={20} theme="auto" aria-hidden="true" />}
          <span className="kp-hb-row-time">{waitingOnYou ? 'waiting' : 'for'} {elapsed(waitingOnYou ? task.updatedAt : task.createdAt, now)}</span>
        </button>
      </li>
    );
  };

  const crumbs = focusNode ? (
    <nav className="kp-hb-crumbs" aria-label="Branch">
      <button type="button" onClick={() => setFocusId(null)}>{projectName(project)}</button>
      {ancestorsOf(forest, focusNode.task.id).map((ancestor) => (
        <span key={ancestor.task.id}>
          <i aria-hidden="true">›</i>
          <button type="button" onClick={() => setFocusId(ancestor.task.id)}>{ancestor.task.title}</button>
        </span>
      ))}
      <i aria-hidden="true">›</i>
      <strong>{focusNode.task.title}</strong>
      {(() => {
        const progress = progressOf(focusNode);
        return progress ? <small>{progress.done}/{progress.total} done</small> : null;
      })()}
    </nav>
  ) : null;

  const goalsStrip =
    view === 'board' && project && onCreateGoal && onUpdateGoal && onDeleteGoal ? (
      <GoalsStrip
        goals={projectGoals}
        tasks={tasks}
        selectedId={activeGoal?.id ?? ''}
        onSelect={setGoalId}
        onCreate={(title) => onCreateGoal(project, title)}
        onUpdate={onUpdateGoal}
        onDelete={onDeleteGoal}
        onError={setError}
      />
    ) : null;

  return (
    <section className="kp-hb" aria-label="Task board">
      <header className="kp-hb-bar">
        <h1 className="kp-view-title">Task board</h1>
        {project && !everyProject && <span className="kp-hb-scope">{projectName(project)}</span>}
        {project && !everyProject && onOpenNotes && (
          <button type="button" className="kp-hb-btn" onClick={() => onOpenNotes(project)}>
            <NotebookText size={14} aria-hidden="true" /> Notes
          </button>
        )}
        <div className="kp-hb-seg" role="group" aria-label="View">
          <button type="button" aria-pressed={view === 'every'} onClick={() => setView('every')}>All projects</button>
          <button type="button" aria-pressed={view === 'roadmap'} onClick={() => setView('roadmap')}>Roadmap</button>
          <button type="button" aria-pressed={view === 'board'} onClick={() => setView('board')}>Board</button>
          <button type="button" aria-pressed={view === 'tree'} onClick={() => setView('tree')}>Tree</button>
          <button type="button" aria-pressed={view === 'live'} onClick={() => setView('live')}>
            Live{running.length + waiting.length > 0 ? ` · ${running.length + waiting.length}` : ''}
          </button>
          <button type="button" aria-pressed={view === 'whiteboard'} onClick={() => setView('whiteboard')}>Whiteboard</button>
        </div>
        {view !== 'whiteboard' && (
          <input className="cc-input kp-hb-search" type="search" aria-label="Search cards" placeholder={everyProject ? 'Search every project' : 'Search key or title'} value={query} onChange={(e) => setQuery(e.target.value)} />
        )}
        {(view === 'board' || view === 'tree') && (
          <button
            type="button"
            className="kp-hb-btn kp-hb-filter"
            aria-haspopup="dialog"
            aria-expanded={Boolean(filterAnchor)}
            onClick={(e) => setFilterAnchor(filterAnchor ? null : e.currentTarget)}
          >
            <ListFilter size={14} aria-hidden="true" /> Filter
            {(filterValue !== 'all' || (view === 'board' && laneBy !== 'none')) && <span className="kp-hb-filter-on">on</span>}
          </button>
        )}
        {(view === 'board' || view === 'tree') && project && (
          <button type="button" className="kp-hb-btn kp-hb-filter" onClick={() => setListing(true)}>
            <ListPlus size={14} aria-hidden="true" /> Bring in a list
          </button>
        )}
        {listing && project && (
          <ListImport
            project={{ id: project, name: projectName(project) }}
            tasks={tasks}
            onClose={() => setListing(false)}
            onDone={(message) => {
              setListing(false);
              onToast?.(message);
              void onWorkspaceCreated?.();
            }}
          />
        )}
        {filterAnchor && (
          <AnchoredMenu anchor={filterAnchor} onClose={closeFilter} label="Filter the board" role="dialog" className="kp-hb-filter-menu">
            <label>
              Show
              <select
                className="cc-input"
                aria-label="Show"
                title="Show only some tasks. Their branches stay."
                value={filterValue}
                onChange={(e) => {
                  const value = e.target.value;
                  setFilter(value.startsWith('agent:') ? { kind: 'all', agentId: value.slice(6) } : { kind: value as TreeFilter['kind'] });
                }}
              >
                {FILTERS.map((item) => (
                  <option key={item.id} value={item.id}>{item.label}</option>
                ))}
                {agents.length > 0 && (
                  <optgroup label="Assigned to">
                    {agents.map((agent) => (
                      <option key={agent.id} value={`agent:${agent.id}`}>{agent.name}</option>
                    ))}
                  </optgroup>
                )}
              </select>
            </label>
            {view === 'board' && (
              <label>
                Group by
                <select className="cc-input" aria-label="Group cards" value={laneBy} onChange={(e) => setLaneBy(e.target.value as LaneBy)}>
                  {LANES.map((lane) => (
                    <option key={lane.id} value={lane.id}>{lane.label}</option>
                  ))}
                </select>
              </label>
            )}
          </AnchoredMenu>
        )}
        {view !== 'roadmap' && projectGoals.length === 0 && goalsStrip}
      </header>

      {error && <p className="kp-hb-error" role="alert">{error}</p>}

      {!everyProject && projectGoals.length > 0 && goalsStrip}

      {view === 'every' && projects.length > 0 ? (
        <EveryProject
          tasks={tasks}
          projects={projects}
          agents={agents}
          asks={asks}
          query={query}
          now={now}
          projectId={project}
          onOpenTask={setOpenId}
          onOpenAsks={onOpenAsks}
          onOpenProject={(id) => {
            onOpenProject?.(id);
            setView('board');
          }}
          onAdd={(id, title) => attempt(onCreate(id, title).then(() => undefined))}
          onGoOn={(id) => attempt(onMove(id, 'todo'))}
        />
      ) : view === 'roadmap' ? (
        <RoadmapPage query={query} />
      ) : view === 'whiteboard' ? (
        project ? (
          <Suspense fallback={<p className="kp-hb-empty">Opening the whiteboard…</p>}>
            <Whiteboard projectId={project} tasks={filterBoard(tasks, { projectId: project })} />
          </Suspense>
        ) : (
          <p className="kp-hb-empty">Add a project to draw on its whiteboard.</p>
        )
      ) : view === 'live' ? (
        <div className="kp-hb-station">
          {running.length + waiting.length === 0 && (
            <p className="kp-hb-empty">Nothing is running and nothing waits for you. Launch a plan from the Orchestrator or move a card to In progress, and it shows here.</p>
          )}
          {running.length > 0 && (
            <section className="kp-hb-room" aria-label="Working now">
              <h3>Working now <b>{running.length}</b></h3>
              <ul>{running.map((task) => liveRow(task, false))}</ul>
            </section>
          )}
          {waiting.length > 0 && (
            <section className="kp-hb-room" aria-label="Waiting for you">
              <h3>Waiting for you <b>{waiting.length}</b></h3>
              <ul>{waiting.map((task) => liveRow(task, true))}</ul>
            </section>
          )}
        </div>
      ) : view === 'tree' && projects.length > 0 ? (
        <div className="kp-hb-scroll kp-tn-explorer">
          {crumbs}
          <form className="kp-hb-add" onSubmit={(e) => { e.preventDefault(); create(); }}>
            <input
              className="cc-input"
              aria-label="New task title"
              placeholder={activeGoal ? `New task for “${activeGoal.title}”` : 'New task, then Enter'}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
            />
            <button type="submit" className="kp-hb-btn is-primary" disabled={!draft.trim()}>
              <Plus size={14} aria-hidden="true" /> Add
            </button>
          </form>
          <div className="kp-tn-tools">
            {forest.roots.some((node) => node.children.length > 0) && (
              <>
                <button type="button" className="kp-hb-btn" onClick={() => setExpanded(new Set(descendantsWithKids(forest.roots)))}>Expand all</button>
                <button type="button" className="kp-hb-btn" onClick={() => setExpanded(new Set())}>Collapse all</button>
              </>
            )}
            <span>{forest.byId.size} task{forest.byId.size === 1 ? '' : 's'}{onMoveTask ? ' · drag a row onto another to nest it, or between rows to reorder' : ''}</span>
          </div>
          {forest.roots.length === 0 ? (
            <p className="kp-hb-hint" role="status">Nothing here yet. Add a task, then use + on a row to break it down, as far as it needs.</p>
          ) : (
            <TaskBranch nodes={focusNode ? [focusNode] : forest.roots} ctx={branchCtx('tree')} />
          )}
          {onMoveTask && treeDrag && (
            <div
              className="kp-tn-rootdrop"
              onDragOver={(e) => e.preventDefault()}
              onDrop={(e) => {
                e.preventDefault();
                place(treeDrag, {});
                setTreeDrag(null);
                setHint(null);
              }}
            >
              Drop here to move it to the top level
            </div>
          )}
        </div>
      ) : projects.length === 0 ? (
        <div className="kp-hb-empty" role="status">
          <p>Cards live in a project. Create your first project, then add, edit and delete cards here.</p>
          {onNewProject && (
            <button type="button" className="kp-hb-btn" onClick={onNewProject}>
              <Plus size={14} aria-hidden="true" /> Create a project
            </button>
          )}
        </div>
      ) : (
        <div className="kp-hb-scroll" style={{ '--kp-hb-cols': boardColumnWidths(scope.map((n) => n.task.status), adding) } as CSSProperties}>
          {crumbs}
          {scope.length === 0 && (
            <p className="kp-hb-hint" role="status">
              {narrowing
                ? `Nothing in ${focusNode ? focusNode.task.title : projectName(project)} matches.`
                : focusNode
                  ? 'This task has no sub-tasks yet. Add one with the + of a column, and it lands here.'
                  : `A fresh board. Add a card with the + of any column, or ask the Orchestrator for a plan and its cards land here. Open a card to edit or delete it.`}
            </p>
          )}
          <div className="kp-hb-head">
            {BOARD_COLUMNS.map((column) => (
              <span key={column.status}>
                <span className="kp-hb-colname" data-status={column.status}>
                  <i aria-hidden="true" />
                  {column.label} <b>{scope.filter((n) => n.task.status === column.status).length}</b>
                  <button
                    type="button"
                    className="kp-hb-colplus"
                    aria-label={`Add a card to ${column.label}`}
                    aria-expanded={adding === column.status}
                    onClick={() => {
                      setQuick('');
                      setAdding(adding === column.status ? null : column.status);
                    }}
                  >
                    <Plus size={13} aria-hidden="true" />
                  </button>
                </span>
              </span>
            ))}
          </div>
          {lanes.map((lane, laneIndex) => (
            <section key={lane.id} className="kp-hb-lane" aria-label={lane.label}>
              {laneBy !== 'none' && (
                <h3>
                  {lane.label}
                  <span className="kp-hb-progress" role="img" aria-label={`${lane.done} of ${lane.total} done`}>
                    <i style={{ width: `${(lane.done / lane.total) * 100}%` }} />
                  </span>
                  <small>{lane.done}/{lane.total}</small>
                </h3>
              )}
              <div className="kp-hb-cells">
                {BOARD_COLUMNS.map((column) => {
                  const cell = `${lane.id}:${column.status}`;
                  return (
                    <div
                      key={column.status}
                      className={`kp-hb-cell${over === cell ? ' is-over' : ''}${dragged ? ' is-dragging' : ''}`}
                      data-label={column.label}
                      onDragOver={(e) => {
                        e.preventDefault();
                        setOver(cell);
                      }}
                      onDrop={(e) => {
                        e.preventDefault();
                        const id = e.dataTransfer.getData('text/plain') || dragged;
                        setOver(null);
                        setDragged(null);
                        if (id) move(id, column.status);
                      }}
                    >
                      {laneIndex === 0 && adding === column.status && (
                        <input
                          className="cc-input kp-hb-quick"
                          aria-label={`New card in ${column.label}`}
                          placeholder="Title, then Enter"
                          value={quick}
                          autoFocus
                          onChange={(e) => setQuick(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter') createIn(column.status);
                            if (e.key === 'Escape') setAdding(null);
                          }}
                        />
                      )}
                      {lane.cells[column.status].map(card)}
                    </div>
                  );
                })}
              </div>
            </section>
          ))}
        </div>
      )}

      {open && (
        <CardDrawer
          task={open}
          tasks={tasks}
          goals={goals.filter((goal) => goal.projectId === open.projectId)}
          agents={agents}
          members={members}
          projects={projects}
          repositories={repositories}
          projectName={projectName(open.projectId)}
          age={(from) => elapsed(from, now)}
          onUpdate={onUpdate}
          onDelete={onDelete}
          onSplit={async (parent, title) => void (await onCreate(parent.projectId, title, parent.id))}
          onReparent={onMoveTask ? (id, parentId) => onMoveTask(id, parentId ? { parentId } : {}) : undefined}
          onOpen={setOpenId}
          onOpenSession={onOpenSession}
          onWorkspaceCreated={onWorkspaceCreated}
          onToast={onToast}
          onClose={() => setOpenId(null)}
        />
      )}
    </section>
  );
}
