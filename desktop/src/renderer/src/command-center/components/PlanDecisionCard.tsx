import { useState, type ReactElement, type ReactNode } from 'react';
import { CheckCircle2, ChevronRight, FileText } from 'lucide-react';
import type { EngineeringVertical } from '../../../../shared/commandCenter';
import { readOrder } from '../planOrders';
import { MarkdownView } from '../MarkdownView';
import { AgentFace } from './AgentFace';
import { ResultActions } from './ResultActions';
import { RunActivityPanel } from './RunActivityPanel';

export interface PlanProgress {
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
  /** The project the branches belong to, for merging or discarding them from here. */
  projectId?: string;
}

const STATUS_LABEL: Record<string, string> = {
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

/** A plan as a decision: what will change, who does it, how it is checked, and one button. */
export function PlanDecisionCard({ orders, verticals, progress, action, onAskChange, runId, projectId }: PlanDecisionCardProps): ReactElement {
  const [asking, setAsking] = useState(false);
  const [note, setNote] = useState('');
  const launched = progress.length > 0;

  return (
    <section className="kp-decision" aria-label="Plan to approve">
      <header className="kp-decision-head">
        <strong>{launched ? 'Workers started' : 'Your decision'}</strong>
        <span>{orders.length === 1 ? '1 change' : `${orders.length} changes`}</span>
      </header>

      <ul className="kp-decision-list">
        {orders.map((text, index) => {
          const order = readOrder(text);
          const name = specialistName(order.vertical, verticals);
          const now = progress[index];
          return (
            <li key={index} className="kp-decision-item">
              <AgentFace id={order.vertical || 'worker'} name={name} size={40} status={now?.status === 'running' || now?.status === 'in_progress' ? 'running' : 'idle'} />
              <div className="kp-decision-body">
                <div className="kp-decision-who">
                  <span>{name}</span>
                  {now && <ProgressStatus progress={now} />}
                </div>
                <p className="kp-decision-goal">{withInlineCode(order.goal)}</p>
                {now?.outcome && now.status === 'done' ? (
                  // A report is the answer the owner asked for: it is read as formatted text, and a
                  // long one scrolls inside the card instead of pushing the thread away.
                  <details className="kp-decision-report" open>
                    <summary>Report</summary>
                    <div className="kp-decision-report-body">
                      <MarkdownView markdown={now.outcome} />
                    </div>
                  </details>
                ) : (
                  now?.outcome && <p className="kp-decision-outcome">{now.outcome}</p>
                )}
                {now?.status === 'done' && now.branch && <ResultActions projectId={projectId} branch={now.branch} />}
                <div className="kp-decision-facts">
                  {order.files.map((file) => (
                    <span key={file} className="kp-decision-fact"><FileText size={13} aria-hidden="true" />{file}</span>
                  ))}
                  {order.verify && (
                    <span className="kp-decision-fact"><CheckCircle2 size={13} aria-hidden="true" />Checked with {order.verify}</span>
                  )}
                </div>
                <details className="kp-decision-order">
                  <summary><ChevronRight size={13} aria-hidden="true" />Full order</summary>
                  <pre>{order.text}</pre>
                </details>
              </div>
            </li>
          );
        })}
      </ul>

      {runId && <RunActivityPanel runId={runId} />}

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
