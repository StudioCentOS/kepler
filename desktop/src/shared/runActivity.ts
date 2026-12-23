/**
 * What the thread says about a run after the Orchestrator dispatched it.
 *
 * The control plane writes one row per fact (`task_started`, `evidence`, `review`, `run_finished`,
 * and the engine's own `swarm_event` rows). This module turns a row into one readable line or into
 * nothing, so the plan card and the review see the same words and an unknown event cannot crash the
 * thread.
 */

export type RunActivityTone = 'work' | 'ok' | 'fail' | 'info';

export interface RunActivityLine {
  /** Stable across reconnects: the event id, or kind plus task when the stream had no id. */
  key: string;
  tone: RunActivityTone;
  title: string;
  detail?: string;
}

/** One row of the control plane's run stream. */
export interface RunStreamEvent {
  id?: number | string;
  kind?: string;
  agent?: string;
  payload?: unknown;
  /** Server timestamp (ISO 8601); live events without one are stamped on receipt. */
  created_at?: string;
}

function asRecord(value: unknown): Record<string, unknown> {
  return typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : {};
}

function text(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

/** A task id is a UUID, and the first block is enough to tell two workers apart in a thread. */
function shortId(value: unknown): string {
  const id = text(value);
  return id.length > 8 ? id.slice(0, 8) : id;
}

function list(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [];
}

function keyOf(event: RunStreamEvent, payload: Record<string, unknown>): string {
  if (event.id !== undefined && event.id !== '') return String(event.id);
  return [text(event.kind), text(payload.task_id), text(event.agent)].filter(Boolean).join(':');
}

/**
 * One line for the thread, or `null` when the row adds nothing a person would read: the wave and
 * the engine's own `finished` repeat what `task_started` and `run_finished` already say.
 */
export function runActivityLine(event: RunStreamEvent): RunActivityLine | null {
  const payload = asRecord(event.payload);
  const kind = text(event.kind);
  const key = keyOf(event, payload);
  const worker = text(event.agent);

  if (kind === 'evidence') {
    const passed = payload.passed === true;
    const commands = list(payload.commands);
    const exitCodes = Array.isArray(payload.exit_codes) ? payload.exit_codes : [];
    const commit = text(payload.commit_sha);
    const facts = [
      commands.length > 0 ? commands.join(' · ') : '',
      exitCodes.length > 0 ? `exit ${exitCodes.map((code) => String(code)).join(', ')}` : '',
      commit ? `commit ${commit.slice(0, 8)}` : '',
    ].filter(Boolean);
    // Green, and nothing says that the check looks at the work: never shown as a pass.
    const unproven = passed ? text(payload.unproven) : '';
    return {
      key,
      tone: unproven ? 'info' : passed ? 'ok' : 'fail',
      title: unproven ? 'Not proven' : passed ? 'Evidence passed' : 'Evidence failed',
      detail: [unproven, ...facts].filter(Boolean).join(' · ') || undefined,
    };
  }

  if (kind === 'review') {
    const passed = payload.passed === true;
    const reviewer = text(payload.reviewer);
    const notes = list(payload.notes);
    const who = reviewer ? ` by ${reviewer.split('/').pop()}` : '';
    const silent = payload.answered === false;
    return {
      key,
      tone: passed ? 'ok' : 'fail',
      title: passed ? `Review approved${who}` : silent ? `No verdict${who}` : `Review rejected${who}`,
      detail: notes.length > 0 ? notes.join(' · ') : undefined,
    };
  }

  if (kind === 'task_dispatched') {
    const status = text(payload.status) || 'done';
    const files = list(payload.changed_files);
    const models = list(payload.models).map((model) => model.split('/').pop() ?? model);
    const commit = text(payload.commit_sha);
    const detail = [
      files.length > 0 ? files.join(', ') : '',
      models.length > 0 ? models.join(', ') : '',
      commit ? `commit ${commit.slice(0, 8)}` : '',
    ]
      .filter(Boolean)
      .join(' · ');
    return {
      key,
      tone: status !== 'done' ? 'fail' : payload.unproven === true ? 'info' : 'ok',
      title: status !== 'done' ? 'Worker failed' : payload.unproven === true ? 'Worker finished, not proven' : 'Worker finished',
      detail: detail || undefined,
    };
  }

  if (kind === 'work_saved') {
    const branch = text(payload.branch) || 'the working branch';
    const place = payload.saved === true ? `saved on ${branch}, not pushed` : 'still in its own copy';
    const safe = payload.safe === true;
    return {
      key,
      tone: safe ? 'ok' : 'fail',
      title: safe ? `${payload.partial === true ? 'The orders that passed are saved' : 'Saved'} on ${branch} and pushed` : `Not safe, only on this machine: ${place}`,
      detail: text(payload.reason) || undefined,
    };
  }

  if (kind === 'work_taken_back') {
    const branch = text(payload.branch) || 'the working branch';
    const safe = payload.safe === true;
    return { key, tone: safe ? 'info' : 'fail', title: safe ? `Taken back from ${branch} and pushed` : `Taken back from ${branch}, only on this machine`, detail: text(payload.reason) || undefined };
  }

  if (kind === 'work_kept') {
    const accepted = payload.accepted === true;
    return {
      key,
      tone: accepted ? 'info' : 'fail',
      title: payload.cut_off === true ? 'Cut off by a restart, only on this machine'
        : accepted ? 'Not merged yet, only on this machine' : 'Work not accepted, only on this machine',
      detail: list(payload.folders).join(' · ') || undefined,
    };
  }

  if (kind === 'run_finished') {
    const status = text(payload.status) || 'done';
    const cost = typeof payload.cost_usd === 'number' ? payload.cost_usd : null;
    const unproven = typeof payload.unproven === 'number' && payload.unproven > 0;
    return {
      key,
      tone: status !== 'done' ? 'fail' : unproven ? 'info' : 'ok',
      title: status !== 'done' ? 'Run failed' : unproven ? 'Run finished, not proven' : 'Run finished',
      detail: cost !== null ? `$${cost.toFixed(4)}` : undefined,
    };
  }

  if (kind === 'swarm_event') {
    const type = text(payload.type);
    if (type === 'task_started') {
      // The engine sends one per attempt: the second one is the same worker trying again.
      const attempt = typeof payload.attempt === 'number' ? payload.attempt : 1;
      return {
        key,
        tone: 'work',
        title: attempt > 1 ? 'Worker retried' : 'Worker started',
        detail:
          [shortId(payload.task_id), worker, attempt > 1 ? `attempt ${attempt}` : ''].filter(Boolean).join(' · ') ||
          undefined,
      };
    }
    if (type === 'model_downgraded') {
      const from = text(payload.from) || 'default';
      const to = text(payload.to);
      const reason = text(payload.reason);
      const taskId = text(payload.task_id);
      const task = taskId.length > 24 ? shortId(taskId) : taskId;
      const detail = [task, to ? `${from} -> ${to}` : '', reason].filter(Boolean).join(' · ');
      return {
        key,
        tone: 'info',
        title: 'Model downgraded',
        detail: detail || undefined,
      };
    }
    if (type === 'cost_warning') {
      const spent = typeof payload.spent_usd === 'number' ? payload.spent_usd : null;
      const warn = typeof payload.warn_usd === 'number' ? payload.warn_usd : null;
      return {
        key,
        tone: 'info',
        title: 'Run near its budget',
        detail: spent !== null && warn !== null ? `$${spent.toFixed(4)} of $${warn.toFixed(4)}` : undefined,
      };
    }
    if (type === 'integrated') {
      const conflicts = list(payload.conflicts);
      const branch = text(payload.branch);
      return {
        key,
        tone: conflicts.length > 0 ? 'fail' : 'info',
        title: conflicts.length > 0 ? 'Integration has conflicts' : 'Branches integrated',
        detail: [branch, conflicts.join(', ')].filter(Boolean).join(' · ') || undefined,
      };
    }
    return null;
  }

  return null;
}

/** The lines of a run, deduplicated by key so a reconnect cannot print the same fact twice. */
export function runActivityLines(events: RunStreamEvent[]): RunActivityLine[] {
  const seen = new Set<string>();
  const lines: RunActivityLine[] = [];
  for (const event of events) {
    const line = runActivityLine(event);
    if (!line || seen.has(line.key)) continue;
    seen.add(line.key);
    lines.push(line);
  }
  return lines;
}
