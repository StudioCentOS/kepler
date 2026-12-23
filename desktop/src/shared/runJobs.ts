/**
 * The events of a run, told as the jobs a person asked for: one job per order, with its attempts, its
 * time and its steps. The engine names a task after the first file of its order until the worker ends,
 * and by its id afterwards; both names lead to the same job here.
 */
import { runActivityLine, type RunActivityLine, type RunStreamEvent } from './runActivity';

export interface RunJob {
  attempts: number;
  /** Milliseconds between the first and the last event of the job. */
  ms: number;
  steps: Array<RunActivityLine & { at: number }>;
  /** The order whose review gave no verdict: the review alone can be asked again, once. */
  unjudged?: string;
}

export interface RunStory {
  jobs: RunJob[];
  /** Where the work of the whole run ended up: pushed, or only on this machine. */
  place?: RunActivityLine;
  /** The branch the saved work can be taken back from. */
  undo?: string;
}

/** The name the engine gives to an order: its first file without folders and extension. */
export function engineName(files: string[]): string {
  return files[0]?.split(/[\\/]/).pop()?.split('.')[0]?.trim() || 'order';
}

export function runStory(events: RunStreamEvent[], orders: Array<{ files: string[]; taskId?: string }>): RunStory {
  const jobs: RunJob[] = orders.map(() => ({ attempts: 0, ms: 0, steps: [] }));
  const names = orders.map((order) => engineName(order.files));
  let place: RunActivityLine | undefined;
  let undo: string | undefined;
  for (const event of events) {
    const line = runActivityLine(event);
    if (!line) continue;
    const payload = (event.payload ?? {}) as Record<string, unknown>;
    if (event.kind === 'work_saved' || event.kind === 'work_kept' || event.kind === 'work_taken_back') place = line;
    if (event.kind === 'work_saved' || event.kind === 'work_taken_back') undo = event.kind === 'work_saved' && payload.commit ? String(payload.branch) : undefined;
    const task = typeof payload.task_id === 'string' ? payload.task_id : '';
    if (!task) continue;
    const name = task.replace(/^review-/, '');
    const found = orders.findIndex((order, index) => order.taskId === task || names[index] === name || names[index] === name.replace(/-\d+$/, ''));
    const job = jobs[found >= 0 ? found : jobs.length === 1 ? 0 : -1];
    if (!job) continue;
    if (event.kind === 'review') job.unjudged = payload.answered === false && payload.again !== true && payload.delivery ? task : undefined;
    if (payload.type === 'task_started') job.attempts = Math.max(job.attempts, Number(payload.attempt ?? 1));
    job.steps.push({ ...line, at: Date.parse(event.created_at ?? '') });
  }
  for (const job of jobs) {
    const times = job.steps.map((step) => step.at).filter(Number.isFinite);
    job.ms = times.length > 1 ? Math.max(...times) - Math.min(...times) : 0;
  }
  return { jobs, place, undo };
}

/** `45s`, `11m`, `1h 5m`. */
export function shortTime(ms: number): string {
  const seconds = Math.round(ms / 1000);
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.round(seconds / 60);
  return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}
