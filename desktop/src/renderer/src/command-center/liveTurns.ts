// The answers being written right now, one per conversation. Choosing another project changes what is on
// screen and nothing else: every answer keeps its own state here until it ends.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { SwarmBoardMessage, SwarmSubagentProgress } from '../../../shared/storeCatalog';
import type { AgentRow } from './agentStatus';
import type { ClientBrainArtifact, ClientBrainToolTrace, ClientRichBrainTurn, StreamBrainDispatch } from './apiClient';

export interface LiveTurn {
  projectId?: string;
  startedAt: string;
  streaming: boolean;
  thinking: string;
  tools: ClientBrainToolTrace[];
  delta: string;
  artifacts: ClientBrainArtifact[];
  subagents: SwarmSubagentProgress[];
  messages: SwarmBoardMessage[];
  dispatch: StreamBrainDispatch | null;
  error: string | null;
}

export type LiveTurns = Readonly<Record<string, LiveTurn>>;

export const NO_LIVE_TURN: LiveTurn = {
  startedAt: '', streaming: false, thinking: '', tools: [], delta: '', artifacts: [], subagents: [], messages: [], dispatch: null, error: null,
};

/** A direct turn ends within ten minutes on the server; past that an empty answer is a lost one. */
export const TURN_LIMIT_MS = 11 * 60 * 1000;

/** Replaces the item with the same id, or adds it at the end. */
export function upsert<T extends { id: string }>(items: T[], item: T): T[] {
  return items.some((known) => known.id === item.id) ? items.map((known) => (known.id === item.id ? item : known)) : [...items, item];
}

/** An answer the server is still writing: it exists, it is empty, and it is recent. */
export function isUnfinished(turn: ClientRichBrainTurn | undefined, now = Date.now()): boolean {
  return Boolean(
    turn && turn.role === 'assistant' && !turn.content.trim() && !turn.metrics && turn.artifacts.length === 0 &&
    now - Date.parse(turn.createdAt) < TURN_LIMIT_MS,
  );
}

/** The thread without the empty answer that the live view already draws. */
export function settledTurns(turns: ClientRichBrainTurn[], working: boolean): ClientRichBrainTurn[] {
  return working && isUnfinished(turns.at(-1)) ? turns.slice(0, -1) : turns;
}

export interface LiveTurnsApi {
  all: LiveTurns;
  of: (sessionId: string | null) => LiveTurn;
  isStreaming: (sessionId: string | null) => boolean;
  /** Starts an answer; the signal ends it when the owner presses Stop. */
  start: (sessionId: string, projectId?: string) => AbortSignal;
  patch: (sessionId: string, change: (turn: LiveTurn) => Partial<LiveTurn>) => void;
  /** Drops what a finished answer left behind. An answer still being written, or an error, stays. */
  settle: (sessionId: string) => void;
  forget: (sessionId: string) => void;
  stop: (sessionId: string) => void;
}

export function useLiveTurns(): LiveTurnsApi {
  const [all, setAll] = useState<LiveTurns>({});
  const latest = useRef<LiveTurns>(all);
  const controllers = useRef(new Map<string, AbortController>());

  const update = useCallback((change: (turns: LiveTurns) => LiveTurns) => {
    latest.current = change(latest.current);
    setAll(latest.current);
  }, []);

  const patch = useCallback<LiveTurnsApi['patch']>((sessionId, change) => {
    update((turns) => {
      const turn = turns[sessionId];
      return turn ? { ...turns, [sessionId]: { ...turn, ...change(turn) } } : turns;
    });
  }, [update]);

  const forget = useCallback((sessionId: string) => {
    controllers.current.get(sessionId)?.abort();
    controllers.current.delete(sessionId);
    update((turns) => Object.fromEntries(Object.entries(turns).filter(([id]) => id !== sessionId)));
  }, [update]);

  const start = useCallback<LiveTurnsApi['start']>((sessionId, projectId) => {
    controllers.current.get(sessionId)?.abort();
    const controller = new AbortController();
    controllers.current.set(sessionId, controller);
    update((turns) => ({ ...turns, [sessionId]: { ...NO_LIVE_TURN, projectId, startedAt: new Date().toISOString(), streaming: true } }));
    return controller.signal;
  }, [update]);

  const settle = useCallback((sessionId: string) => {
    const turn = latest.current[sessionId];
    if (turn && !turn.streaming && !turn.error) forget(sessionId);
  }, [forget]);

  const stop = useCallback((sessionId: string) => {
    controllers.current.get(sessionId)?.abort();
    patch(sessionId, () => ({ streaming: false }));
  }, [patch]);

  const of = useCallback((sessionId: string | null) => (sessionId ? all[sessionId] : undefined) ?? NO_LIVE_TURN, [all]);
  const isStreaming = useCallback((sessionId: string | null) => Boolean(sessionId && latest.current[sessionId]?.streaming), []);

  // Only closing the whole workspace lets go of the answers.
  useEffect(() => {
    const open = controllers.current;
    return () => open.forEach((controller) => controller.abort());
  }, []);

  return useMemo(() => ({ all, of, isStreaming, start, patch, settle, forget, stop }), [all, of, isStreaming, start, patch, settle, forget, stop]);
}

/** Runs `refresh` once for a burst of events. A steady flow of events never postpones it. */
export function refreshQueue(refresh: (withTurns: boolean) => void): { push: (withTurns: boolean, delay: number) => void; clear: () => void } {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let turns = false;
  return {
    push(withTurns, delay) {
      turns ||= withTurns;
      timer ??= setTimeout(() => {
        const due = turns;
        timer = null;
        turns = false;
        refresh(due);
      }, delay);
    },
    clear() {
      if (timer) clearTimeout(timer);
      timer = null;
    },
  };
}

/** The conversations being answered, as rows of the project they belong to. */
export function chatRows(turns: LiveTurns, waiting?: ClientRichBrainTurn): AgentRow[] {
  const row = (key: string, projectId: string, at: string): AgentRow =>
    ({ key: `chat:${key}`, state: 'working', name: 'Orchestrator', faceId: 'orchestrator', projectId, detail: 'Answering in chat', at });
  const rows = Object.entries(turns).flatMap(([id, turn]) => (turn.streaming && turn.projectId ? [row(id, turn.projectId, turn.startedAt)] : []));
  return waiting?.projectId ? [...rows, row(waiting.sessionId, waiting.projectId, waiting.createdAt)] : rows;
}
