/* Pure helpers that say why a Runtime badge shows what it shows. */

export type DiagnosticTone = 'neutral' | 'accent' | 'warn' | 'danger' | 'ok';

export interface Diagnosis {
  label: string;
  tone: DiagnosticTone;
  reason: string;
  /** True when the way out is the Models & Keys tab. */
  opensModels?: boolean;
}

export interface DaemonStateLike {
  enabled?: boolean;
}

export interface RealtimeDetail {
  phase?: string;
  attempt?: number;
  lastError?: string;
}

function withoutTrailingDot(text: string): string {
  return text.trim().replace(/\.+$/, '');
}

/** State and diagnosis are separate: a daemon that is switched off is not a fault. */
export function describeDaemon(state: DaemonStateLike | null | undefined): Diagnosis {
  if (!state) {
    return {
      label: 'Unknown',
      tone: 'neutral',
      reason: 'The daemon state has not been loaded from the server yet.',
    };
  }
  if (state.enabled) {
    return {
      label: 'Enabled',
      tone: 'ok',
      reason: 'The scheduler runs the active mandates on its cycle.',
    };
  }
  return {
    label: 'Paused',
    tone: 'neutral',
    reason: 'The daemon is switched off: mandates do not run until it is enabled.',
  };
}

/** A stream that is not connected always carries a reason, even when the client reports no detail. */
export function describeRealtime(connected: boolean, detail?: RealtimeDetail | null): Diagnosis {
  if (connected) {
    return { label: 'Connected', tone: 'ok', reason: 'The live event stream is open.' };
  }
  const parts: string[] = [];
  if (detail?.phase) parts.push(`Phase: ${withoutTrailingDot(detail.phase)}.`);
  if (typeof detail?.attempt === 'number' && detail.attempt > 0) parts.push(`Attempt ${detail.attempt}.`);
  if (detail?.lastError) parts.push(`Last error: ${withoutTrailingDot(detail.lastError)}.`);
  return {
    label: 'Reconnecting',
    tone: 'warn',
    reason:
      parts.length > 0
        ? parts.join(' ')
        : 'The live event stream is not connected, and the client has not reported a phase or an error yet.',
  };
}

/** The model of the chat comes first: with one that answers, no route of your own is not a fault. */
export function describeRoutes(count: number, chat?: { name: string; available: boolean } | null): Diagnosis {
  if (chat?.available) {
    const added = count > 0 ? `${count} model${count === 1 ? '' : 's'} of your own connected.` : 'No model of your own is connected.';
    return { label: 'Answers', tone: 'ok', reason: `The chat uses ${chat.name}. ${added}` };
  }
  if (count > 0) {
    return {
      label: `${count} configured`,
      tone: 'ok',
      reason: `${count} model route${count === 1 ? ' is' : 's are'} configured.`,
    };
  }
  return {
    label: 'None configured',
    tone: 'warn',
    reason: 'No model route is configured. Add a provider key in Models & Keys.',
    opensModels: true,
  };
}
