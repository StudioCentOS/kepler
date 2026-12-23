import { useMemo, useState, type ReactElement, type ReactNode } from 'react';
import { ChevronRight } from 'lucide-react';
import { runStory, shortTime } from '../../../../shared/runJobs';
import type { EngineeringVertical } from '../../../../shared/commandCenter';
import { jobTitle, readOrder } from '../planOrders';
import { MarkdownView } from '../MarkdownView';
import { ResultActions } from './ResultActions';
import { ReviewAgain } from './ReviewAgain';
import { TakeBack } from './TakeBack';
import { useRunEvents } from '../useRunEvents';

export interface PlanProgress {
  taskId?: string;
  status: string;
  outcome: string;
  /** The branch a finished worker left, when it left one. */
  branch?: string;
  /** Done, and nothing proves that its check looks at the work. */
  unproven?: boolean;
}

interface PlanDecisionCardProps {
  orders: string[];
  verticals: EngineeringVertical[];
  progress: PlanProgress[];
  /** The launch button, absent once the plan has been launched. */
  action: ReactNode;
  onAskChange?: (note: string) => void;
  /** The run this plan started, when it did: its workers, evidence and review follow in the card. */
  runId?: string;
  /** Runs of the same jobs in this conversation: which one this is, and whether a later one took over. */
  attempt?: { number: number; of: number };
  /** The project the branches belong to, for merging or discarding them from here. */
  projectId?: string;
  /** A reviewer reads this order again: the card follows it like work in progress. */
  onReviewAgain?: (taskId: string) => void;
}

const STATUS_LABEL: Record<string, string> = {
  unjudged: 'No verdict',
  running: 'Working',
  in_progress: 'Working',
  pending: 'Waiting',
  review: 'In review',
  done: 'Done',
  unproven: 'Done, not proven',
  failed: 'Failed',
  blocked: 'Blocked',
};

function ProgressStatus({ progress }: { progress: PlanProgress }): ReactElement {
  const status = progress.status === 'done' && progress.unproven ? 'unproven' : progress.status;
  return <span className="kp-decision-status" data-status={status}>{STATUS_LABEL[status] ?? status}</span>;
}

function specialistName(id: string, verticals: EngineeringVertical[]): string {
  const known = verticals.find((v) => v.id === id || v.code === id);
  if (known) return known.name;
  const words = id.replace(/^v\d+-/i, '').replaceAll('-', ' ');
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : 'Worker';
}

/** `code` in a sentence as code, with no backticks left on screen. */
export function withInlineCode(text: string): ReactNode[] {
  return text.split(/(`[^`]+`)/g).map((part, index) =>
    part.length > 2 && part.startsWith('`') && part.endsWith('`') ? <code key={index}>{part.slice(1, -1)}</code> : part,
  );
}

/** What a closed job says about a failure: its first line, without the output that follows. */
function firstLine(text: string): string {
  return text.split('\n')[0]!.trim();
}

/**
 * A plan as a list of jobs, one line each: what it does, how it stands and how long it took. The files,
 * the check, the review and the order itself are inside, for who wants to look.
 */
export function PlanDecisionCard({ orders, verticals, progress, action, onAskChange, runId, projectId, attempt, onReviewAgain }: PlanDecisionCardProps): ReactElement {
  const [asking, setAsking] = useState(false);
  const [note, setNote] = useState('');
  const launched = progress.length > 0;
  const plan = useMemo(() => orders.map(readOrder), [orders]);
  const busy = progress.some((task) => ['running', 'in_progress', 'pending', 'review'].includes(task.status));
  const events = useRunEvents(runId, busy);
  const story = runStory(events, plan.map((order, index) => ({ files: order.files, taskId: progress[index]?.taskId })));
  const replaced = Boolean(attempt && attempt.number < attempt.of);

  return (
    <section className="kp-decision" data-replaced={replaced || undefined} aria-label={launched ? 'Work' : 'Plan to approve'}>
      {!launched && (
        <header className="kp-decision-head">
          <strong>Your decision</strong>
          <span>{orders.length === 1 ? '1 change' : `${orders.length} changes`}</span>
        </header>
      )}

      <ul className="kp-decision-list">
        {plan.map((order, index) => {
          const now = progress[index];
          const job = story.jobs[index]!;
          // Nobody refused it: its reviewer said neither yes nor no.
          const unjudged = now?.status === 'failed' && Boolean(job.unjudged);
          const report = now?.status === 'done' && now.outcome ? now.outcome : '';
          const facts = [
            attempt && attempt.of > 1 ? `try ${attempt.number} of ${attempt.of}` : job.attempts > 1 ? `${job.attempts} tries` : '',
            job.ms > 0 ? shortTime(job.ms) : '',
          ].filter(Boolean);
          return (
            <li key={index}>
              {/* A report is the answer the owner asked for, so it is open. */}
              <details className="kp-job" open={Boolean(report) || undefined}>
                <summary>
                  <ChevronRight className="kp-job-turn" size={14} aria-hidden="true" />
                  <span className="kp-job-goal">{withInlineCode(jobTitle(order))}</span>
                  {facts.length > 0 && <span className="kp-job-facts">{facts.join(' · ')}</span>}
                  {now?.status && <ProgressStatus progress={unjudged ? { ...now, status: 'unjudged' } : now} />}
                  {now?.outcome && !report && <span className="kp-job-why">{firstLine(now.outcome)}</span>}
                </summary>
                <div className="kp-job-body">
                  {report ? (
                    <div className="kp-decision-report-body">
                      <MarkdownView markdown={report} />
                    </div>
                  ) : (
                    now?.outcome && <p className="kp-decision-outcome">{now.outcome}</p>
                  )}
                  {job.steps.length > 0 && (
                    <ol className="kp-job-steps" aria-label="Steps">
                      {job.steps.map((step) => (
                        <li key={step.key} data-tone={step.tone} title={step.detail}>{step.title}</li>
                      ))}
                    </ol>
                  )}
                  <dl className="kp-job-details">
                    {jobTitle(order).toLowerCase() !== order.goal.toLowerCase() && (
                      <>
                        <dt>Goal</dt>
                        <dd>{order.goal}</dd>
                      </>
                    )}
                    {order.files.length > 0 && (
                      <>
                        <dt>Files</dt>
                        <dd>{order.files.map((file) => <code key={file} title={file}>{file}</code>)}</dd>
                      </>
                    )}
                    {order.verify && (
                      <>
                        <dt>Check</dt>
                        <dd><code>{order.verify}</code></dd>
                      </>
                    )}
                    <dt>Agent</dt>
                    <dd>{specialistName(order.vertical, verticals)}</dd>
                  </dl>
                  {/* Work that is on the branch already has nothing left to merge or to discard. */}
                  {now?.status === 'done' && now.branch && story.place?.tone !== 'ok' && <ResultActions projectId={projectId} branch={now.branch} />}
                  <details className="kp-decision-order">
                    <summary><ChevronRight size={13} aria-hidden="true" />Full order</summary>
                    <pre>{order.text}</pre>
                  </details>
                </div>
              </details>
              {/* In sight, not under the fold of the row: it is the one thing left to do. */}
              {unjudged && !replaced && <ReviewAgain taskId={job.unjudged!} onAsked={onReviewAgain} />}
            </li>
          );
        })}
      </ul>

      {/* While a reviewer reads it again, the last word on this work is not said yet. */}
      {story.place && !replaced && !(busy && story.place.tone === 'fail') && (
        <p className="kp-decision-place" data-tone={story.place.tone} role="status">
          {story.place.title}
          {story.place.tone === 'fail' && story.place.detail && <span>{story.place.detail}</span>}
        </p>
      )}
      {story.undo && runId && !replaced && !busy && <TakeBack runId={runId} branch={story.undo} />}

      {!launched && (
        <footer className="kp-decision-foot">
          <p>Nothing runs until you launch it.</p>
          {onAskChange && (
            <button type="button" className="kp-decision-secondary" aria-expanded={asking} onClick={() => setAsking(!asking)}>
              Ask for changes
            </button>
          )}
          {action}
        </footer>
      )}

      {asking && !launched && (
        <form
          className="kp-decision-ask"
          onSubmit={(event) => {
            event.preventDefault();
            if (!note.trim()) return;
            onAskChange?.(note.trim());
            setAsking(false);
            setNote('');
          }}
        >
          <input className="cc-input" aria-label="What should change" placeholder="What should change?" value={note} onChange={(event) => setNote(event.target.value)} autoFocus />
          <button type="submit" className="kp-decision-secondary">Send</button>
        </form>
      )}
    </section>
  );
}
