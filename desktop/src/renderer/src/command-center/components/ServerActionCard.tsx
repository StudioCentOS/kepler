import { useState, type ReactElement } from 'react';
import { Check, CircleAlert, Hourglass, X } from 'lucide-react';
import { api, type ClientBrainArtifact } from '../apiClient';

type State = NonNullable<ClientBrainArtifact['actionState']>;

const STATE_LABEL: Record<State, string> = {
  pending: 'Waiting for you',
  done: 'Done',
  failed: 'Failed',
  dropped: 'Dropped',
  expired: 'Too old to confirm',
};

/**
 * A change the Orchestrator made on the server, or proposed and keeps waiting on. A proposed change
 * runs only when the owner answers here (or says yes to a voice client): the buttons call the server
 * with the owner's own session, which text the model read cannot do.
 */
export function ServerActionCard({
  artifact,
  turnId,
  onToast,
}: {
  artifact: ClientBrainArtifact;
  turnId?: string;
  onToast?: (message: string) => void;
}): ReactElement {
  const [answer, setAnswer] = useState<{ state: State; message: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const state: State = answer?.state ?? artifact.actionState ?? 'pending';
  const message = answer?.message ?? artifact.summary;
  const index = artifact.actionIndex;
  // A terminal is drawn in columns: under the first line its screen keeps a letter of one width.
  const lines = artifact.title.startsWith('Read the terminal') ? (message ?? '').split('\n') : [];
  const said = lines[0] ?? message;
  const screen = lines.slice(1);

  async function decide(decision: 'confirm' | 'cancel'): Promise<void> {
    if (!turnId || index === undefined || busy) return;
    setBusy(true);
    try {
      const result = await api.confirmChatAction(turnId, index, decision);
      setAnswer({ state: decision === 'cancel' ? 'dropped' : result.ok ? 'done' : 'failed', message: result.message });
    } catch (error) {
      onToast?.(error instanceof Error ? error.message : 'The server did not answer.');
    } finally {
      setBusy(false);
    }
  }

  const Icon = state === 'done' ? Check : state === 'pending' ? Hourglass : state === 'failed' ? CircleAlert : X;
  return (
    <section className="kp-action-card" data-state={state} aria-label="Change made by the Orchestrator">
      <div className="kp-action-head">
        <Icon size={14} aria-hidden="true" />
        <b>{artifact.title}</b>
        <span className="kp-decision-status" data-status={state}>
          {STATE_LABEL[state]}
        </span>
      </div>
      {said && <p className="kp-action-message">{said}</p>}
      {screen.length > 0 && <pre className="kp-action-screen">{screen.join('\n')}</pre>}
      {state === 'pending' && turnId && index !== undefined && (
        <div className="kp-action-buttons">
          <button type="button" className="cc-btn cc-btn-primary" disabled={busy} onClick={() => void decide('confirm')}>
            Confirm
          </button>
          <button type="button" className="cc-btn" disabled={busy} onClick={() => void decide('cancel')}>
            Cancel
          </button>
        </div>
      )}
    </section>
  );
}
