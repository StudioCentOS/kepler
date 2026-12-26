// Who is doing what, the way Herdr tells it: needs you, working, waiting, done, idle.
import type { Agent, AgentRun, EngineeringVertical, HerdrSession, Project, Repository, Task, TaskStatus } from '../../../shared/commandCenter';

export type AttentionState = 'needs_you' | 'working' | 'waiting' | 'done' | 'idle';

export interface AttentionMeta {
  state: AttentionState;
  label: string;
  hint: string;
}

/** One vocabulary for every screen: what needs the owner first, then what is moving, what is queued, what finished, what rests. */
export const ATTENTION_STATES: ReadonlyArray<AttentionMeta> = [
  { state: 'needs_you', label: 'Needs you', hint: 'Waiting for your answer or decision' },
  { state: 'working', label: 'Working', hint: 'An agent is working on it' },
  { state: 'waiting', label: 'Waiting', hint: 'Queued or waiting on another step' },
  { state: 'done', label: 'Done', hint: 'Finished' },
  { state: 'idle', label: 'Idle', hint: 'Nothing underway' },
];

export const ATTENTION_BY_STATE: Readonly<Record<AttentionState, AttentionMeta>> = Object.fromEntries(
  ATTENTION_STATES.map((meta) => [meta.state, meta]),
) as Record<AttentionState, AttentionMeta>;

export function attentionMeta(state: AttentionState): AttentionMeta {
  return ATTENTION_BY_STATE[state];
}

export function attentionLabel(state: AttentionState): string {
  return ATTENTION_BY_STATE[state].label;
}

/** Lower rank is more urgent: a project shows the most urgent state among its agents. */
export function attentionRank(state: AttentionState): number {
  return ATTENTION_STATES.findIndex((meta) => meta.state === state);
}

/** Kept as the older name for the same states. */
export type AgentState = AttentionState;
export const AGENT_STATES: ReadonlyArray<{ state: AttentionState; label: string }> = ATTENTION_STATES;

/** Task states keep their distinct names; the visual vocabulary is shared. */
export const TASK_STATUS_META: Readonly<Record<TaskStatus, { label: string; attention: AttentionState }>> = {
  backlog: { label: 'Backlog', attention: 'idle' },
  todo: { label: 'To do', attention: 'waiting' },
  in_progress: { label: 'In progress', attention: 'working' },
  in_review: { label: 'In review', attention: 'needs_you' },
  blocked: { label: 'Blocked', attention: 'needs_you' },
  done: { label: 'Done', attention: 'done' },
};

export function taskAttention(status: TaskStatus | string): AttentionState {
  return TASK_STATUS_META[status as TaskStatus]?.attention ?? 'idle';
}

export function taskStatusLabel(status: TaskStatus | string): string {
  return TASK_STATUS_META[status as TaskStatus]?.label ?? status;
}

export function taskNeedsYou(status: TaskStatus | string): boolean {
  return taskAttention(status) === 'needs_you';
}

/** The shared state of a Herdr session; stopped history is not listed. */
export function sessionAttention(state: HerdrSession['state']): AttentionState | null {
  switch (state) {
    case 'awaiting_input':
    case 'failed':
      return 'needs_you';
    case 'running':
    case 'starting':
      return 'working';
    case 'completed':
      return 'done';
    case 'idle':
      return 'idle';
    case 'disconnected':
    case 'runtime_unavailable':
      return 'waiting';
    default:
      return null;
  }
}

export interface AgentRow {
  key: string;
  state: AttentionState;
  name: string;
  faceId: string;
  projectId: string;
  detail: string;
  /** A terminal session opens on the Agents screen; a task opens on the Board. */
  sessionId?: string;
  at: string;
}

const DONE_WINDOW_MS = 24 * 60 * 60 * 1000;
const DONE_SHOWN = 6;

/** The project a terminal works for: the one it was given, or the one whose folder it is in. */
export function sessionProject(session: HerdrSession, projects: Project[], repositories: Repository[]): string | undefined {
  if (projects.some((p) => p.id === session.projectId)) return session.projectId;
  const cwd = session.workingDirectory;
  const repo = repositories.find((r) => r.localPath && cwd && (cwd === r.localPath || cwd.startsWith(`${r.localPath}/`)));
  return projects.some((p) => p.id === repo?.projectId) ? repo?.projectId : undefined;
}

function sessionState(session: HerdrSession): { state: AttentionState; detail: string } | null {
  const state = sessionAttention(session.state);
  if (!state) return null;
  switch (session.state) {
    case 'awaiting_input':
      return { state, detail: 'Needs your answer' };
    case 'failed':
      return { state, detail: 'Failed' };
    default:
      return { state, detail: session.cliName };
  }
}

function taskState(task: Task): { state: AttentionState; detail: string } | null {
  // A person moved this card, or a roadmap brought it in: no agent is on it. It still needs you when it asks, and what
  // waits for the check of an agent does not ask.
  const taken = task.controlPlaneTaskId || task.linkedRunIds?.length || task.assigneeAgentId || task.workerName;
  if (!taken && (task.status !== 'blocked' || task.blockedBy === 'worker')) return null;
  switch (task.status) {
    case 'in_progress':
      return { state: 'working', detail: task.title };
    case 'in_review':
      return { state: 'needs_you', detail: `Review: ${task.title}` };
    case 'blocked':
      return { state: 'needs_you', detail: `Blocked: ${task.title}` };
    case 'done':
      return { state: 'done', detail: task.title };
    default:
      return null;
  }
}

/** A run that is moving or waiting for an approval. Queued, finished and stopped runs are not agents at work. */
function runState(run: AgentRun): { state: AttentionState; detail: string } | null {
  if (run.status === 'running') return { state: 'working', detail: run.summary };
  if (run.status === 'awaiting_approval') return { state: 'needs_you', detail: `Approval: ${run.summary}` };
  return null;
}

/** Runs and agent names that rows may also come from. Workers the Orchestrator launches are runs, not board cards. */
export interface LiveWork {
  runs: AgentRun[];
  agents: Agent[];
}

/** Every agent worth a row, newest first inside each state. Work without a project is not listed. */
export function agentRows(
  sessions: HerdrSession[],
  tasks: Task[],
  projects: Project[],
  repositories: Repository[],
  verticals: EngineeringVertical[],
  now = Date.now(),
  live: LiveWork = { runs: [], agents: [] },
): AgentRow[] {
  const name = (verticalId: string | undefined, fallback: string): string => verticals.find((v) => v.id === verticalId)?.name ?? fallback;
  const rows: AgentRow[] = [];

  for (const session of sessions) {
    const found = sessionState(session);
    const projectId = sessionProject(session, projects, repositories);
    if (!found || !projectId) continue;
    const who = name(session.verticalId, session.title);
    rows.push({ key: session.id, ...found, name: who, faceId: session.verticalId || session.id, projectId, sessionId: session.id, at: session.lastActivityAt ?? '' });
  }
  for (const task of tasks) {
    const found = taskState(task);
    if (!found || !projects.some((p) => p.id === task.projectId)) continue;
    // "auto" says how the worker was chosen, not who it is.
    const who = name(task.verticalId, task.workerName && task.workerName !== 'auto' ? task.workerName : task.key);
    rows.push({ key: task.id, ...found, name: who, faceId: task.verticalId || task.id, projectId: task.projectId, at: task.updatedAt });
  }
  // A run that a board card already shows (the card lists it) is one agent, not two.
  const shown = new Set(tasks.flatMap((task) => task.linkedRunIds ?? []));
  for (const run of live.runs) {
    const found = runState(run);
    if (!found || shown.has(run.id) || !run.projectId || !projects.some((p) => p.id === run.projectId)) continue;
    const who = live.agents.find((agent) => agent.id === run.agentId)?.name ?? 'Orchestrator';
    const at = run.events.at(-1)?.timestamp ?? run.startedAt;
    rows.push({ key: `run:${run.id}`, ...found, name: who, faceId: run.agentId || run.id, projectId: run.projectId, at });
  }

  rows.sort((a, b) => b.at.localeCompare(a.at));
  const recent = new Set(
    rows.filter((row) => row.state === 'done' && now - Date.parse(row.at) < DONE_WINDOW_MS).slice(0, DONE_SHOWN).map((row) => row.key),
  );
  return rows.filter((row) => row.state !== 'done' || recent.has(row.key));
}

/** The state a whole project shows: the most urgent one among its agents. */
export function projectState(rows: AgentRow[], projectId: string): AttentionState | undefined {
  return ATTENTION_STATES.find(({ state }) => rows.some((row) => row.projectId === projectId && row.state === state))?.state;
}

/** The rows that have just started waiting or just finished: worth telling the owner. */
export function agentNews(before: Map<string, AttentionState>, rows: AgentRow[]): AgentRow[] {
  return rows.filter((row) => (row.state === 'needs_you' || row.state === 'done') && before.has(row.key) && before.get(row.key) !== row.state);
}

/** The one line that says it. */
export function newsText(news: AgentRow[]): string | null {
  const [first, ...rest] = news;
  if (!first) return null;
  const label = first.detail.trim() || first.name;
  const what = first.state === 'needs_you' ? 'is waiting for you' : 'has finished';
  return `${label.length > 64 ? `${label.slice(0, 63)}…` : label} ${what}${rest.length ? `, and ${rest.length} more` : ''}`;
}
