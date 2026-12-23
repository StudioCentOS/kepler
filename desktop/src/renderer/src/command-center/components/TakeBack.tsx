import { useState, type ReactElement } from 'react';
import { api } from '../apiClient';

/** Undoes the saved work of a run with a new commit on the working branch. Asks once before it does. */
export function TakeBack({ runId, branch }: { runId: string; branch: string }): ReactElement {
  const [state, setState] = useState<'ready' | 'sure' | 'busy' | 'done'>('ready');
  const [said, setSaid] = useState('');

  async function undo(): Promise<void> {
    setState('busy');
    try {
      const { safe, reason } = await api.takeBack(runId);
      setSaid(safe ? `Taken back from ${branch} and pushed.` : `Taken back from ${branch}, but only on this machine. ${reason ?? ''}`);
      setState('done');
    } catch (error) {
      setSaid(error instanceof Error ? error.message : 'It was not taken back.');
      setState('ready');
    }
  }

  return (
    <div className="kp-job-again is-run">
      {state === 'sure' || state === 'busy' ? (
        <>
          <button type="button" className="kp-decision-secondary" disabled={state === 'busy'} onClick={() => void undo()}>
            {state === 'busy' ? 'Taking it back…' : 'Yes, take it back'}
          </button>
          <button type="button" className="kp-decision-secondary" disabled={state === 'busy'} onClick={() => setState('ready')}>Keep it</button>
          <p>A new commit on {branch} undoes this work and is pushed. What came after stays.</p>
        </>
      ) : (
        state === 'ready' && <button type="button" className="kp-decision-secondary" onClick={() => { setSaid(''); setState('sure'); }}>Take this work back</button>
      )}
      {said && <p role="status">{said}</p>}
    </div>
  );
}
