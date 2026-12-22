import { useState, type ReactElement } from 'react';
import { api } from '../apiClient';

/** Work that nobody judged, because its reviewer gave no verdict: asks for the review alone. */
export function ReviewAgain({ taskId }: { taskId: string }): ReactElement {
  const [state, setState] = useState<'ready' | 'asked' | string>('ready');

  async function ask(): Promise<void> {
    setState('asked');
    try {
      await api.reviewAgain(taskId);
    } catch (error) {
      setState(error instanceof Error ? error.message : 'The review did not start.');
    }
  }

  return (
    <div className="kp-job-again">
      <button type="button" className="kp-decision-secondary" disabled={state !== 'ready'} onClick={() => void ask()}>
        Review again
      </button>
      <p role="status">
        {state === 'ready' ? 'The reviewer gave no verdict. The work stays as it is and is saved only if the new review says OK.' : state === 'asked' ? 'A reviewer is reading the delivered work.' : state}
      </p>
    </div>
  );
}
