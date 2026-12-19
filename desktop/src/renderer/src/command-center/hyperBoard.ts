/** The board as data: columns by status, one swimlane per agent, project or priority. */
import type { Agent, Project, Task, TaskPriority, TaskStatus } from '../../../shared/commandCenter';

export const BOARD_COLUMNS: ReadonlyArray<{ status: TaskStatus; label: string }> = [
  { status: 'backlog', label: 'Backlog' },
  { status: 'todo', label: 'To do' },
  { status: 'in_progress', label: 'In progress' },
  { status: 'in_review', label: 'In review' },
  { status: 'blocked', label: 'Blocked' },
  { status: 'done', label: 'Done' },
];

export type LaneBy = 'none' | 'agent' | 'project' | 'priority';

export interface BoardFilter {
  projectId?: string;
  agentId?: string;
  query?: string;
}

export interface Lane {
  id: string;
  label: string;
  cells: Record<TaskStatus, Task[]>;
  total: number;
  done: number;
}

const PRIORITIES: ReadonlyArray<{ id: TaskPriority; label: string }> = [
  { id: 'critical', label: 'Critical' },
  { id: 'high', label: 'High' },
  { id: 'medium', label: 'Medium' },
  { id: 'low', label: 'Low' },
];
const UNASSIGNED = 'unassigned';
const ALL = 'all';
const WORKER = 'worker:';
const rank = (priority: TaskPriority): number => PRIORITIES.findIndex((p) => p.id === priority);

export function filterBoard(tasks: readonly Task[], filter: BoardFilter): Task[] {
  const query = filter.query?.trim().toLowerCase() ?? '';
  return tasks.filter(
    (task) =>
      (!filter.projectId || task.projectId === filter.projectId) &&
      (!filter.agentId || task.assigneeAgentId === filter.agentId) &&
      (!query || task.title.toLowerCase().includes(query) || task.key.toLowerCase().includes(query)),
  );
}

export function buildLanes(
  tasks: readonly Task[],
  laneBy: LaneBy,
  names: { agents: readonly Agent[]; projects: readonly Project[] },
): Lane[] {
  const laneId = (task: Task): string =>
    laneBy === 'none' ? ALL : laneBy === 'agent' ? (task.assigneeAgentId ?? (task.workerName ? `${WORKER}${task.workerName}` : UNASSIGNED)) : laneBy === 'project' ? task.projectId : task.priority;
  const label = (id: string): string => {
    if (laneBy === 'none') return 'Cards';
    if (laneBy === 'priority') return PRIORITIES.find((p) => p.id === id)?.label ?? id;
    if (id === UNASSIGNED) return 'Unassigned';
    if (id.startsWith(WORKER)) return id.slice(WORKER.length);
    const list: ReadonlyArray<{ id: string; name: string }> = laneBy === 'agent' ? names.agents : names.projects;
    return list.find((item) => item.id === id)?.name ?? id;
  };

  const lanes = new Map<string, Lane>();
  for (const task of tasks) {
    const id = laneId(task);
    let lane = lanes.get(id);
    if (!lane) {
      const cells = Object.fromEntries(BOARD_COLUMNS.map((c) => [c.status, [] as Task[]])) as Record<TaskStatus, Task[]>;
      lane = { id, label: label(id), cells, total: 0, done: 0 };
      lanes.set(id, lane);
    }
    lane.cells[task.status].push(task);
    lane.total += 1;
    if (task.status === 'done') lane.done += 1;
  }

  for (const lane of lanes.values()) {
    for (const cell of Object.values(lane.cells)) {
      cell.sort((a, b) => rank(a.priority) - rank(b.priority) || b.updatedAt.localeCompare(a.updatedAt));
    }
  }

  return [...lanes.values()].sort((a, b) => {
    if (laneBy === 'priority') return rank(a.id as TaskPriority) - rank(b.id as TaskPriority);
    if (a.id === UNASSIGNED) return 1;
    if (b.id === UNASSIGNED) return -1;
    return a.label.localeCompare(b.label);
  });
}

/** The columns with no card in them, so a board with nothing on it still shows where cards go. */
export function emptyLane(): Lane {
  const cells = Object.fromEntries(BOARD_COLUMNS.map((c) => [c.status, [] as Task[]])) as Record<TaskStatus, Task[]>;
  return { id: ALL, label: 'Cards', cells, total: 0, done: 0 };
}

export function nextStatus(status: TaskStatus, direction: -1 | 1): TaskStatus | null {
  const index = BOARD_COLUMNS.findIndex((c) => c.status === status);
  return BOARD_COLUMNS[index + direction]?.status ?? null;
}

/** The line a card shows under its title: why it is blocked, or the last thing that happened that is news. */
export function cardNote(task: Pick<Task, 'status' | 'blockedReason' | 'events'>): string | undefined {
  if (task.status === 'blocked' && task.blockedReason) return task.blockedReason;
  const last = task.events.at(-1);
  if (!last || /^Created task\b/i.test(last.summary)) return undefined;
  return last.summary;
}

/** The Live view: what is being worked on, and what waits for a person. */
export function liveGroups(tasks: readonly Task[]): { working: Task[]; waiting: Task[] } {
  const byAge = (a: Task, b: Task): number => Date.parse(b.updatedAt) - Date.parse(a.updatedAt);
  return {
    working: tasks.filter((t) => t.status === 'in_progress').sort(byAge),
    waiting: tasks.filter((t) => t.status === 'blocked' || t.status === 'in_review').sort(byAge),
  };
}
