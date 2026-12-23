import { useEffect, useRef } from 'react';

/** The project follows the conversation that is open, so an answer never lands in the one looked at before.
 * It moves once for each conversation: a project chosen by hand afterwards stays. */
export function useConversationProject(
  sessionId: string | null,
  sessions: ReadonlyArray<{ id: string; projectId?: string | null }>,
  follow: (projectId: string) => void,
): void {
  const projectId = sessions.find((session) => session.id === sessionId)?.projectId ?? '';
  const latest = useRef(follow);
  latest.current = follow;
  useEffect(() => {
    if (sessionId && projectId) latest.current(projectId);
  }, [sessionId, projectId]);
}
