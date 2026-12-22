import { useEffect, useState, type ReactElement } from 'react';
import { Activity, CheckCircle2, CircleDot, XCircle } from 'lucide-react';
import { runActivityLine, type RunActivityLine, type RunActivityTone, type RunStreamEvent } from '../../../../shared/runActivity';
import { streamRunEvents } from '../apiClient';

export interface RunTaskSpan {
  key: string;
  label: string;
  start: number;
  end: number | null;
  tone: RunActivityTone;
  markers: Array<{ at: number; tone: RunActivityTone; title: string }>;
}

interface RunActivity {
  lines: RunActivityLine[];
  spans: RunTaskSpan[];
  /** True while the run's stream is open: the last line may still arrive. */
  live: boolean;
}

function asRecord(value: unknown): Record<string, unknown> {
  return typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : {};
}

function textOf(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function shortId(value: unknown): string {
  const id = textOf(value);
  return id.length > 8 ? id.slice(0, 8) : id;
}

function eventTime(event: RunStreamEvent): number {
  const parsed = event.created_at ? Date.parse(event.created_at) : Number.NaN;
  return Number.isFinite(parsed) ? parsed : Date.now();
}

/**
 * Folds one timed event into the per-worker lanes: start on `task_started`, end and tone on
 * `task_dispatched`, evidence/review as markers on the worker's lane. Untimed or unkeyed
 * events leave the lanes untouched; the line list below stays the readable record.
 */
function applyTiming(prev: RunTaskSpan[], event: RunStreamEvent): RunTaskSpan[] {
  const payload = asRecord(event.payload);
  const at = eventTime(event);
  const kind = textOf(event.kind);

  if (kind === 'swarm_event' && textOf(payload.type) === 'task_started') {
    const taskId = textOf(payload.task_id);
    if (!taskId || prev.some((span) => span.key === taskId)) return prev;
    return [
      ...prev,
      {
        key: taskId,
        label: textOf(event.agent) || shortId(taskId),
        start: at,
        end: null,
        tone: 'work',
        markers: [],
      },
    ];
  }

  if (kind === 'task_dispatched') {
    const taskId = textOf(payload.task_id);
    if (!taskId) return prev;
    return prev.map((span) =>
      span.key === taskId ? { ...span, end: at, tone: runActivityLine(event)?.tone ?? 'fail' } : span,
    );
  }

  if (kind === 'evidence' || kind === 'review') {
    const taskId = textOf(payload.task_id);
    if (!taskId) return prev;
    // The marker says what the line of the same event says.
    const line = runActivityLine(event);
    if (!line) return prev;
    return prev.map((span) =>
      span.key === taskId ? { ...span, markers: [...span.markers, { at, tone: line.tone, title: line.title }] } : span,
    );
  }

  return prev;
}

/**
 * Follows a dispatched run until it finishes. The Orchestrator turn is already over at this point;
 * what streams here is the workers, their evidence and the review.
 */
export function useRunActivity(runId?: string): RunActivity {
  const [lines, setLines] = useState<RunActivityLine[]>([]);
  const [spans, setSpans] = useState<RunTaskSpan[]>([]);
  const [live, setLive] = useState(false);

  useEffect(() => {
    if (!runId) {
      setLines([]);
      setSpans([]);
      setLive(false);
      return;
    }
    setLines([]);
    setSpans([]);
    setLive(true);
    const controller = new AbortController();
    void streamRunEvents(
      runId,
      {
        onEvent: (event) => {
          const line = runActivityLine(event);
          if (line) {
            setLines((prev) => (prev.some((known) => known.key === line.key) ? prev : [...prev, line]));
          }
          setSpans((prev) => applyTiming(prev, event));
          if (event.kind === 'run_finished') {
            setLive(false);
            // The control plane keeps the stream open after the last event: close it, and with it
            // the connection this card holds to the desktop bridge.
            controller.abort();
          }
        },
        onEnd: () => setLive(false),
        onError: () => setLive(false),
      },
      controller.signal,
    );
    return () => controller.abort();
  }, [runId]);

  return { lines, spans, live };
}

const TONE_ICON = {
  work: CircleDot,
  ok: CheckCircle2,
  fail: XCircle,
  info: Activity,
} as const;

function formatDuration(ms: number): string {
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)}s`;
  return `${Math.floor(seconds / 60)}m ${Math.round(seconds % 60)}s`;
}

const MAX_LANES = 12;

/**
 * One lane per worker on a shared time axis: parallel work and waiting stay visible instead
 * of flattening into a chronological list. The waterfall is decorative (`role="img"` with a
 * text summary); the line list under it remains the readable record.
 */
function RunWaterfall({ spans, live }: { spans: RunTaskSpan[]; live: boolean }): ReactElement | null {
  if (spans.length === 0) return null;
  const sorted = [...spans].sort((a, b) => a.start - b.start);
  const times = sorted.flatMap((span) => [span.start, span.end ?? span.start, ...span.markers.map((marker) => marker.at)]);
  const axisStart = Math.min(...times);
  const axisEnd = live ? Math.max(axisStart + 1, Math.max(...times, Date.now())) : Math.max(...times);
  const spanMs = axisEnd - axisStart;
  if (spanMs <= 0) return null;

  const pct = (value: number) => `${(((value - axisStart) / spanMs) * 100).toFixed(2)}%`;
  const failed = sorted.filter((span) => span.tone === 'fail').length;
  const summary = `${sorted.length} workers, ${failed} failed, ${formatDuration(spanMs)}`;
  const visible = sorted.slice(0, MAX_LANES);
  const hidden = sorted.length - visible.length;

  return (
    <div className="kp-waterfall-wrap">
      <div className="kp-waterfall-summary">{summary}</div>
      <div className="kp-waterfall" role="img" aria-label={`Run timeline: ${summary}`}>
        {visible.map((span) => {
          const end = span.end ?? axisEnd;
          const width = Math.max(((end - span.start) / spanMs) * 100, 0.5);
          return (
            <div className="kp-waterfall-row" key={span.key}>
              <span className="kp-waterfall-label">{span.label}</span>
              <div className="kp-waterfall-track" aria-hidden="true">
                <span
                  className="kp-waterfall-bar"
                  data-tone={span.tone}
                  style={{ left: pct(span.start), width: `${width.toFixed(2)}%` }}
                />
                {span.markers.map((marker, index) => (
                  <span
                    key={index}
                    className="kp-waterfall-marker"
                    data-tone={marker.tone}
                    title={marker.title}
                    style={{ left: pct(marker.at) }}
                  />
                ))}
              </div>
            </div>
          );
        })}
        {hidden > 0 && <div className="kp-waterfall-more">+{hidden} more workers</div>}
      </div>
    </div>
  );
}

/** The run's facts under its plan: who started, what the check said, how the review went. */
export function RunActivityPanel({ runId }: { runId?: string }): ReactElement | null {
  const { lines, spans, live } = useRunActivity(runId);
  if (!runId || (lines.length === 0 && !live)) return null;

  return (
    <div className="kp-run-activity" aria-label="Run activity" aria-live="polite">
      <div className="kp-run-activity-head">
        <Activity size={13} aria-hidden="true" />
        <span>Run activity</span>
        {live && <span className="cc-mono kp-ag-badge live">Live</span>}
      </div>
      <RunWaterfall spans={spans} live={live} />
      {lines.length === 0 ? (
        <p className="kp-run-activity-empty">Waiting for the first worker…</p>
      ) : (
        <ul className="kp-run-activity-list">
          {lines.map((line) => {
            const Icon = TONE_ICON[line.tone] ?? Activity;
            return (
              <li key={line.key} data-tone={line.tone} className="kp-run-activity-line">
                <Icon size={13} aria-hidden="true" />
                <span className="kp-run-activity-title">{line.title}</span>
                {line.detail && <span className="kp-run-activity-detail" title={line.detail}>{line.detail}</span>}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
