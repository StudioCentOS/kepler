import { useEffect, useRef, useState, type ReactElement } from 'react';
import { CornerDownLeft, Square, SquareTerminal, X, Check, Plus } from 'lucide-react';
import type { HerdrControlKey, HerdrSession } from '../../../../shared/commandCenter';
import { HerdrXtermSurface } from './HerdrXtermSurface';
import { api } from '../apiClient';

/** How often the live screen of the CLI is read while the session is alive. */
export const CLI_CHAT_POLL_MS = 1500;

/**
 * Session states in which the CLI is still there to talk to. `completed` is one of them: the CLI
 * finished a turn and its pane is still open, so the next message goes to the same session.
 */
export function cliChatIsLive(state: HerdrSession['state']): boolean {
  return state === 'starting' || state === 'running' || state === 'idle' || state === 'awaiting_input' || state === 'completed';
}

const STATE_LABEL: Record<HerdrSession['state'], string> = {
  starting: 'Starting',
  running: 'Working',
  idle: 'Ready',
  awaiting_input: 'Waiting for you',
  completed: 'Finished its turn',
  failed: 'Failed',
  stopped: 'Closed',
  disconnected: 'Disconnected',
  runtime_unavailable: 'Not available',
};

export interface CliChatThreadProps {
  session: HerdrSession;
  /** What the owner typed to this CLI, oldest first. */
  prompts: string[];
  canManage: boolean;
  onSendKey: (key: HerdrControlKey) => void;
  onSendPrompt: (prompt: string) => void;
  onStop: () => void;
  onOpenTerminal: () => void;
  onNewChat: () => void;
  onSession: (session: HerdrSession) => void;
}

/**
 * The selected CLI is the conversation: its own screen streams here, the owner's messages go to it
 * and its questions become buttons. The Orchestrator is not in this path.
 */
export function CliChatThread({
  session,
  prompts,
  canManage,
  onSendKey,
  onSendPrompt,
  onStop,
  onOpenTerminal,
  onNewChat,
  onSession,
}: CliChatThreadProps): ReactElement {
  const live = cliChatIsLive(session.state);
  const [error, setError] = useState('');
  const onSessionRef = useRef(onSession);
  onSessionRef.current = onSession;

  useEffect(() => {
    if (!live) return undefined;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tick = async (): Promise<void> => {
      try {
        const res = await api.captureHerdrSessionOutput(session.id);
        if (!cancelled) {
          onSessionRef.current(res.session);
          setError('');
        }
      } catch (err) {
        if (!cancelled) setError(err instanceof Error ? err.message : 'Could not read the CLI screen');
      }
      if (!cancelled) timer = setTimeout(() => void tick(), CLI_CHAT_POLL_MS);
    };
    void tick();
    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
    };
  }, [session.id, live]);

  const asking = session.state === 'awaiting_input';
  const keyButton = (key: HerdrControlKey, label: string, icon?: ReactElement): ReactElement => (
    <button
      type="button"
      className="cc-btn cc-btn-sm kp-cli-chat-key"
      disabled={!canManage || !live}
      onClick={() => onSendKey(key)}
    >
      {icon}
      {label}
    </button>
  );

  return (
    <section className="kp-cli-chat" aria-label={`${session.cliName} conversation`}>
      {prompts.map((text, index) => (
        <div className="kp-cli-chat-you" key={`${index}-${text.slice(0, 12)}`}>
          {text}
        </div>
      ))}
      <header className="kp-cli-chat-head">
        <span className="kp-cli-chat-name">{session.cliName}</span>
        <span className={`kp-cli-chat-state kp-cli-chat-state-${session.state}`} role="status">
          {STATE_LABEL[session.state]}
        </span>
        {session.branchName ? <span className="kp-cli-chat-branch cc-mono">{session.branchName}</span> : null}
        <span className="kp-cli-chat-spacer" />
        <button type="button" className="cc-btn cc-btn-sm" onClick={onOpenTerminal} aria-label="Open the terminal">
          <SquareTerminal size={12} aria-hidden="true" />
        </button>
        {live ? (
          <button type="button" className="cc-btn cc-btn-sm" disabled={!canManage} onClick={onStop}>
            <Square size={12} aria-hidden="true" />
            Stop
          </button>
        ) : (
          <button type="button" className="cc-btn cc-btn-sm" onClick={onNewChat}>
            <Plus size={12} aria-hidden="true" />
            New chat
          </button>
        )}
      </header>
      <div className="kp-cli-chat-screen">
        <HerdrXtermSurface
          session={session}
          interactive={canManage && live}
          onSendKey={onSendKey}
          onSendPrompt={onSendPrompt}
        />
      </div>
      {asking ? (
        <div className="kp-cli-chat-ask" role="group" aria-label="The CLI is waiting for an answer">
          <span>{session.cliName} is waiting for an answer</span>
          {keyButton('y', 'Yes', <Check size={12} aria-hidden="true" />)}
          {keyButton('n', 'No', <X size={12} aria-hidden="true" />)}
          {keyButton('enter', 'Enter', <CornerDownLeft size={12} aria-hidden="true" />)}
          {keyButton('esc', 'Esc')}
          {keyButton('up', 'Up')}
          {keyButton('down', 'Down')}
        </div>
      ) : null}
      {error ? (
        <div className="kp-cli-chat-error" role="alert">
          {error}
        </div>
      ) : null}
    </section>
  );
}
