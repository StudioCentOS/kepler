import { useEffect, useState } from 'react';
import type { RunStreamEvent } from '../../../shared/runActivity';
import { streamRunEvents } from './apiClient';

/**
 * Follows a dispatched run until it finishes. The Orchestrator turn is already over at this point; what
 * streams here is the workers, their evidence and the review.
 */
export function useRunEvents(runId?: string, busy = false): RunStreamEvent[] {
  const [events, setEvents] = useState<RunStreamEvent[]>([]);
  const [settled, setSettled] = useState(false);
  const open = busy || !settled;

  useEffect(() => {
    setEvents([]);
    setSettled(false);
  }, [runId]);

  // The control plane keeps the stream open after the last event: close it, and with it the connection
  // this card holds to the desktop bridge. A run may end twice, when a review is asked again, so its end
  // counts only when nothing follows it.
  const ended = events[events.length - 1]?.kind === 'run_finished';
  useEffect(() => {
    if (busy) setSettled(false);
    if (busy || !ended) return;
    const timer = setTimeout(() => setSettled(true), 800);
    return () => clearTimeout(timer);
  }, [busy, ended, events.length]);

  useEffect(() => {
    if (!runId || !open) return;
    const controller = new AbortController();
    void streamRunEvents(
      runId,
      {
        onEvent: (event) => {
          // A live event without a time is stamped on receipt; one sent twice counts once.
          const timed = { ...event, created_at: event.created_at ?? new Date().toISOString() };
          setEvents((prev) => (event.id !== undefined && prev.some((known) => known.id === event.id) ? prev : [...prev, timed]));
        },
      },
      controller.signal,
    );
    return () => controller.abort();
  }, [runId, open]);

  return events;
}
