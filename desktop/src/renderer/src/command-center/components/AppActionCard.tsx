import { useEffect, useRef, useState, type ReactElement } from 'react';
import { Check, TriangleAlert } from 'lucide-react';
import type { EngineeringVertical, Project } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { actionDetail, needsConfirmation, runAction, summarizeAction, type AppAction } from '../appActions';

interface AppActionCardProps {
  turnId: string;
  actions: AppAction[];
  /** Valid actions past the limit, which were not run. */
  skipped?: number;
  /** False for an answer from an earlier session: the changes wait for a click instead of running when it is opened. */
  autoRun?: boolean;
  /** Already made, from this window or from another device. */
  made?: boolean;
  projects: Project[];
  verticals: EngineeringVertical[];
  onDone: (projectId: string) => void;
}

const DONE_KEY = 'kepler.actions.done';

const readDone = (): string[] => {
  try {
    return JSON.parse(localStorage.getItem(DONE_KEY) ?? '[]') as string[];
  } catch {
    return [];
  }
};

/** Changes the Orchestrator was asked for in chat: they run directly. Only human-first automations wait for Confirm. */
export function AppActionCard({ turnId, actions, skipped = 0, autoRun: mayRun = true, made = false, projects, verticals, onDone }: AppActionCardProps): ReactElement {
  const [ran, setDone] = useState(() => readDone().includes(turnId));
  const done = made || ran;
  /** Another window took them at the same moment. */
  const [elsewhere, setElsewhere] = useState(false);
  const runsItself = mayRun && !elsewhere;
  const [busy, setBusy] = useState(false);
  const [finished, setFinished] = useState(0);
  const [error, setError] = useState('');
  const autoRun = useRef(false);

  async function run(throughConfirm: boolean): Promise<void> {
    if (busy || done) return;
    setBusy(true);
    setError('');
    try {
      if (!throughConfirm && finished === 0) {
        // A server that does not answer this must not stop what the owner asked for.
        const { first } = await api.reportAppChanges(turnId, 'taken').catch(() => ({ first: true }));
        if (!first) {
          setElsewhere(true);
          return;
        }
      }
      let projectId = '';
      let index = finished;
      // In order: a note may belong to the project created just before it.
      for (; index < actions.length; index += 1) {
        const action = actions[index]!;
        if (!throughConfirm && needsConfirmation(action)) break;
        projectId = await runAction(action, projects, verticals);
        setFinished(index + 1);
      }
      if (index >= actions.length) {
        localStorage.setItem(DONE_KEY, JSON.stringify([...readDone(), turnId].slice(-200)));
        setDone(true);
        await api.reportAppChanges(turnId, 'done').catch(() => undefined);
        onDone(projectId);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : 'That did not work.');
    } finally {
      setBusy(false);
    }
  }

  const next = actions[finished];
  const waitingForOwner = !!next && needsConfirmation(next);

  useEffect(() => {
    if (!runsItself || done || busy || error || autoRun.current || !next || waitingForOwner) return;
    autoRun.current = true;
    void run(false).finally(() => {
      autoRun.current = false;
    });
  }, [done, busy, error, next, waitingForOwner]); // eslint-disable-line react-hooks/exhaustive-deps

  const showButton = !done && (waitingForOwner || !!error || !runsItself);
  return (
    <div className="kp-act" role="group" aria-label="Changes to the app">
      <p className="kp-act-head">
        {done ? `${actions.length} ${actions.length === 1 ? 'change' : 'changes'} made` : `${actions.length} ${actions.length === 1 ? 'change' : 'changes'} to make`}
        {!done && finished > 0 ? ` · ${finished} done` : ''}
      </p>
      <ul>
        {actions.map((action, index) => {
          const detail = actionDetail(action);
          return (
            <li key={index} data-done={done || index < finished}>
              {done || index < finished ? <Check size={14} aria-label="Done" /> : <span aria-hidden="true">•</span>}
              <span>
                {summarizeAction(action)}
                {detail && (
                  <details>
                    <summary>Show text</summary>
                    <p>{detail}</p>
                  </details>
                )}
              </span>
            </li>
          );
        })}
      </ul>
      {skipped > 0 && (
        <p role="status" className="kp-act-note">
          {skipped} more {skipped === 1 ? 'change was' : 'changes were'} left out because one answer may make at most 40. Ask again for the rest.
        </p>
      )}
      {error && (
        <p role="alert">
          <TriangleAlert size={14} aria-hidden="true" /> {error}
        </p>
      )}
      {showButton && (
        <button type="button" className="kp-ws-primary" disabled={busy} onClick={() => void run(true)}>
          {busy ? 'Working…' : error ? 'Try again' : waitingForOwner ? 'Confirm' : 'Make these changes'}
        </button>
      )}
      {done && <span className="kp-act-done">Done</span>}
    </div>
  );
}
