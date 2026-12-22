import { useEffect, useState } from 'react';
import type { RunStreamEvent } from '../../../shared/runActivity';
import { streamRunEvents } from './apiClient';

/**
 * Follows a dispatched run until it finishes. The Orchestrator turn is already over at this point; what
 * streams here is the workers, their evidence and the review.
 */
export function useRunEvents(runId?: string): RunStreamEvent[] {
  const [events, setEvents] = useState<RunStreamEvent[]>([]);

  useEffect(() => {
    setEvents([]);
    if (!runId) return;
    const controller = new AbortController();
    void streamRunEvents(
      runId,
      {
        onEvent: (event) => {
          // A live event without a time is stamped on receipt; one sent twice counts once.
          const timed = { ...event, created_at: event.created_at ?? new Date().toISOString() };
          setEvents((prev) => (event.id !== undefined && prev.some((known) => known.id === event.id) ? prev : [...prev, timed]));
          // The control plane keeps the stream open after the last event: close it, and with it the
          // connection this card holds to the desktop bridge.
          if (event.kind === 'run_finished') controller.abort();
        },
      },
      controller.signal,
    );
    return () => controller.abort();
  }, [runId]);

  return events;
}
