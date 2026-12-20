import type { ReactElement } from 'react';
import { ListChecks } from 'lucide-react';

export interface TaskProgressItem {
  taskId: string;
  title: string;
  status: string;
  /** Set when the same plan runs with several models: the comparison shows each model itself. */
  model?: string;
}

const STATUS_LABEL: Record<string, string> = {
  running: 'Working',
  in_progress: 'Working',
  pending: 'Waiting',
  queued: 'Waiting',
  review: 'In review',
  in_review: 'In review',
  done: 'Done',
  failed: 'Failed',
  blocked: 'Blocked',
};

/** The words for a worker task status, mirroring the plan card below this header. */
export function taskProgressLabel(status: string): string {
  return STATUS_LABEL[status] ?? status.replaceAll('_', ' ');
}

export interface TaskProgressSummary {
  done: number;
  failed: number;
  total: number;
  /** e.g. "2 of 5 done", plus "· 1 failed" when a worker failed. */
  label: string;
}

/** Counts a run's tasks into the one line the header shows. Only `done` counts as done. */
export function summarizeTaskProgress(tasks: TaskProgressItem[]): TaskProgressSummary {
  const done = tasks.filter((task) => task.status === 'done').length;
  const failed = tasks.filter((task) => task.status === 'failed').length;
  const label = `${done} of ${tasks.length} done${failed > 0 ? ` · ${failed} failed` : ''}`;
  return { done, failed, total: tasks.length, label };
}

/**
 * The dispatched plan at a glance: a done/total count and every task with its status,
 * above the plan card that carries the detail. Renders nothing until a plan has tasks.
 *
 * Refresh is the caller's job: the thread already polls `api.planTasks` for a launched
 * plan while its tasks are unfinished (`useLaunchedTasks` in AntigravityThreadView), and
 * each poll lands here as new `tasks`, so the count and statuses move with the run.
 */
export function TaskProgressHeader({ tasks }: { tasks: TaskProgressItem[] }): ReactElement | null {
  if (tasks.length === 0) return null;
  // A comparison has its own columns with the same tasks; a second list above them says nothing new.
  if (tasks.some((task) => task.model)) return null;
  const summary = summarizeTaskProgress(tasks);
  const pct = Math.round((summary.done / summary.total) * 100);

  return (
    <section className="kp-ag-dispatch kp-task-progress" aria-label="Task progress">
      <div className="kp-ag-dispatch-head">
        <ListChecks size={13} aria-hidden="true" />
        <span>Task progress</span>
        <span className="cc-mono kp-ag-badge" aria-live="polite">
          {summary.label}
        </span>
      </div>
      <div
        className="kp-task-progress-track"
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={summary.total}
        aria-valuenow={summary.done}
        aria-label={`Tasks done: ${summary.label}`}
      >
        <span style={{ width: `${pct}%` }} />
      </div>
      <ul className="kp-task-progress-list">
        {tasks.map((task) => (
          <li key={task.taskId || task.title}>
            <span className="kp-task-progress-title">{task.title.trim() || 'Untitled task'}</span>
            <span className="kp-decision-status" data-status={task.status}>
              {taskProgressLabel(task.status)}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
