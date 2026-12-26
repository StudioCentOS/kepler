/** One board over every project: what waits for the owner, what moves, what comes next, what is finished. */
import type { Project, Task } from '../../../shared/commandCenter';
import type { NeedsYouEntry } from './needsYou';

export type EveryColumn = 'todo' | 'doing' | 'yours' | 'done';

export const EVERY_COLUMNS: ReadonlyArray<{ id: EveryColumn; label: string; empty: string }> = [
  { id: 'todo', label: 'To do', empty: 'Nothing is planned.' },
  { id: 'doing', label: 'In progress', empty: 'Nothing is moving right now.' },
  { id: 'yours', label: 'Waiting for you', empty: 'Nothing waits for you.' },
  { id: 'done', label: 'Done this week', empty: 'Nothing finished this week.' },
];

/** What a person decides in one day. The rest waits its turn, and the board says how much it is. */
export const YOURS_A_DAY = 3;
const WEEK = 7 * 86_400_000;
const RANK: Record<Task['priority'], number> = { critical: 0, high: 1, medium: 2, low: 3 };

/**
 * The column a card is in, seen from the owner's chair. In progress means that somebody is at work, so a card
 * stopped for any other reason waits its turn again. One called done with nothing that proves it is not finished.
 */
export function everyColumn(task: Pick<Task, 'status' | 'blockedBy' | 'evidence'>): EveryColumn {
  if (task.status === 'blocked') return task.blockedBy === 'owner' ? 'yours' : 'todo';
  if (task.status === 'in_progress' || task.status === 'in_review') return 'doing';
  if (task.status === 'done') return task.evidence.length > 0 ? 'done' : 'doing';
  return 'todo';
}

/** The word that explains a card which is not where its column alone would say. */
export function stuckWord(task: Pick<Task, 'status' | 'evidence'>): string | undefined {
  if (task.status === 'blocked') return 'Stopped';
  if (task.status === 'done') return 'No proof yet';
  if (task.status === 'in_review') return 'Being checked';
  return undefined;
}

export interface ProjectCards {
  project: Project;
  tasks: Task[];
}

export interface EveryBoard {
  /** A yes or a no somebody asked for: they stop a run, so they come before the cards. */
  asks: NeedsYouEntry[];
  yours: Task[];
  /** What waits after today's three. */
  later: number;
  doing: ProjectCards[];
  todo: ProjectCards[];
  done: ProjectCards[];
  counts: Record<EveryColumn, number>;
}

const first = (a: Task, b: Task): number => RANK[a.priority] - RANK[b.priority] || b.updatedAt.localeCompare(a.updatedAt);
const newest = (a: Task, b: Task): number => b.updatedAt.localeCompare(a.updatedAt);
/** Work a worker holds now, then what goes on, then what is checked. What has no proof comes last. */
const pace = (task: Task): number => (isLive(task) ? 0 : task.status === 'in_progress' ? 1 : task.status === 'in_review' ? 2 : 3);
const moving = (a: Task, b: Task): number => pace(a) - pace(b) || newest(a, b);

/** A worker has it in its hands now, not only a mark on the board. */
export function isLive(task: Pick<Task, 'status' | 'controlPlaneTaskId'>): boolean {
  return task.status === 'in_progress' && Boolean(task.controlPlaneTaskId);
}

function byProject(tasks: Task[], projects: readonly Project[]): ProjectCards[] {
  const groups = new Map<string, Task[]>();
  for (const task of tasks) groups.set(task.projectId, [...(groups.get(task.projectId) ?? []), task]);
  return [...groups].flatMap(([id, own]) => {
    const project = projects.find((item) => item.id === id);
    return project ? [{ project, tasks: own }] : [];
  });
}

export function everyBoard(tasks: readonly Task[], projects: readonly Project[], asks: readonly NeedsYouEntry[], now: number, query = ''): EveryBoard {
  const open = projects.filter((project) => project.status !== 'archived');
  const word = query.trim().toLowerCase();
  const name = new Map(open.map((project) => [project.id, project.name.toLowerCase()]));
  const mine = tasks.filter((task) => {
    const project = name.get(task.projectId);
    return project !== undefined && (!word || `${task.title} ${task.key} ${project}`.toLowerCase().includes(word));
  });
  const inside = (column: EveryColumn): Task[] => mine.filter((task) => everyColumn(task) === column);
  const yours = inside('yours').sort(first);
  const doing = inside('doing').sort(moving);
  const todo = inside('todo').sort(first);
  const done = inside('done').filter((task) => now - Date.parse(task.updatedAt) < WEEK).sort(newest);
  const shownAsks = asks.filter((ask) => !word || `${ask.title} ${ask.detail}`.toLowerCase().includes(word));
  const room = Math.max(0, YOURS_A_DAY - shownAsks.length);
  return {
    asks: shownAsks,
    yours: yours.slice(0, room),
    later: Math.max(0, yours.length - room),
    doing: byProject(doing, open),
    todo: byProject(todo, open),
    done: byProject(done, open),
    counts: { yours: shownAsks.length + yours.length, doing: doing.length, todo: todo.length, done: done.length },
  };
}
