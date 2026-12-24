import { useCallback, useEffect, useRef, useState, type ReactElement } from 'react';
import { FitAddon } from '@xterm/addon-fit';
import { Terminal as XTerm } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { Plus, Power, RotateCw, Square, Terminal, Trash2, X } from 'lucide-react';
import { api, ApiError, connectWebPty, type WebPtySession } from '../apiClient';
import { terminalRemoval } from '../installSummary';
import { useAsk } from './InstallConfirm';
import { forgetTerminal, projectTerminal, rememberTerminal } from '../projectTerminals';

export interface LiveWebTerminalProps {
  projectId?: string;
  /** The projects by id, to say where an open terminal is. */
  projectNames?: Record<string, string>;
  onClose: () => void;
}

export function LiveWebTerminal({ projectId, projectNames = {}, onClose }: LiveWebTerminalProps): ReactElement {
  const [cwdLabel, setCwdLabel] = useState('workspace');
  const [mode, setMode] = useState('connecting');
  const [status, setStatus] = useState<'starting' | 'live' | 'closed' | 'error'>('starting');
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  /** The open terminals, shown when the server has no place for another one. */
  const [taken, setTaken] = useState<WebPtySession[]>([]);
  /** The terminals of this project, oldest first, and the one on screen. */
  const [mine, setMine] = useState<WebPtySession[]>([]);
  const [shown, setShown] = useState<string | null>(null);
  const { ask, question } = useAsk();

  const hostRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<XTerm | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const connRef = useRef<{ sendInput: (d: string) => void; resize: (c: number, r: number) => void; close: () => void } | null>(null);
  const sessionRef = useRef<string | null>(null);
  /** Grows every time the view changes terminal, so a late answer is recognised. */
  const viewRef = useRef(0);

  const listMine = useCallback(async (): Promise<WebPtySession[]> => {
    const { sessions } = await api.listWebPtySessions();
    return sessions.filter((item) => (item.projectId ?? '') === (projectId ?? ''));
  }, [projectId]);

  // The programs in the terminals start and end on their own.
  useEffect(() => {
    let left = false;
    const load = (): void => {
      if (!document.hidden) void listMine().then((list) => { if (!left) setMine(list); }, () => undefined);
    };
    load();
    const timer = setInterval(load, 4000);
    return () => { left = true; clearInterval(timer); };
  }, [listMine, shown]);

  /** Shows another terminal of the project, or a new one. The one on screen goes on. */
  async function show(id?: string): Promise<void> {
    const current = sessionRef.current;
    if (id) rememberTerminal(projectId, id);
    else if (current) forgetTerminal(projectId, current);
    await startSession(!id);
  }

  /** Stops looking at the terminal. The program in it goes on. */
  function detach(): void {
    viewRef.current += 1;
    connRef.current?.close();
    connRef.current = null;
    sessionRef.current = null;
  }

  /** Ends the terminal and the program in it: only when the owner asks. */
  async function endSession(): Promise<void> {
    const sid = sessionRef.current;
    detach();
    if (!sid) return;
    forgetTerminal(projectId, sid);
    await api.closeWebPtySession(sid).catch(() => undefined);
  }

  /** The terminal this project already has, when it is still alive on the server, unless a new one is asked. */
  async function openTerminal(cols: number, rows: number, fresh: boolean): Promise<{ id: string; label?: string; mode?: string }> {
    const kept = projectTerminal(projectId);
    if (kept) {
      // Asked first: after a restart of the server the kept one is gone.
      const listed = await listMine().then((list) => list.some((item) => item.id === kept), () => true);
      const alive = listed && await api.resizeWebPtySession(kept, cols, rows).then(() => true, (error: unknown) => {
        if (error instanceof ApiError && error.status === 404) return false;
        throw error;
      });
      if (alive) return { id: kept };
      forgetTerminal(projectId, kept);
    }
    // Another one it has open, from this page or from another device.
    const other = fresh ? undefined : (await listMine().catch(() => [])).at(-1);
    if (other) {
      rememberTerminal(projectId, other.id);
      return { id: other.id, label: other.cwdLabel };
    }
    const { session } = await api.createWebPtySession({ projectId, cols, rows });
    rememberTerminal(projectId, session.id);
    return { id: session.id, label: session.cwdLabel, mode: session.mode };
  }

  /** Runs `go` at once when nothing is at work in the terminal, and asks first when a program is, or when nobody can tell. */
  async function askWhenBusy(verb: 'End' | 'Restart', id: string | null, go: () => void): Promise<void> {
    const open = await api.listWebPtySessions().then(({ sessions }) => sessions, () => null);
    const item = open?.find((session) => session.id === id);
    if (id && (!open || item?.running)) ask(terminalRemoval(verb, item?.program), go);
    else go();
  }

  /** Ends the terminal the owner picked, then opens the one that had no place. */
  async function endOther(id: string): Promise<void> {
    await api.closeWebPtySession(id).catch(() => undefined);
    await startSession();
  }

  async function startSession(fresh = false): Promise<void> {
    detach();
    const view = viewRef.current;
    setStatus('starting');
    setErrorMsg(null);
    setTaken([]);
    // The head says it is starting: a line written here would stay above the first prompt.
    const term = termRef.current;
    term?.reset();

    try {
      const cols = term?.cols ?? 100;
      const rows = term?.rows ?? 22;
      const { id: sid, label, mode: kind } = await openTerminal(cols, rows, fresh);
      // Another project was chosen meanwhile: its own view is up, this terminal waits.
      if (viewRef.current !== view) return;
      sessionRef.current = sid;
      setShown(sid);
      if (label) setCwdLabel(label);
      if (kind) setMode(kind);

      const conn = connectWebPty(sid, {
        onReady: (info) => {
          if (info.cwdLabel) setCwdLabel(info.cwdLabel);
          setMode(info.mode);
          setStatus('live');
          termRef.current?.focus();
          try {
            fitRef.current?.fit();
            if (termRef.current) {
              conn.resize(termRef.current.cols, termRef.current.rows);
            }
          } catch {
            // Ignore initial fit error
          }
        },
        onData: (chunk) => {
          termRef.current?.write(chunk);
        },
        onExit: (code) => {
          termRef.current?.writeln(`\r\n\x1b[33m[process exited with code ${code}]\x1b[0m`);
          setStatus('closed');
          forgetTerminal(projectId, sid);
        },
        onError: (err) => {
          setErrorMsg(err);
          setStatus('error');
        },
      });
      connRef.current = conn;
    } catch (err) {
      if (viewRef.current !== view) return;
      setErrorMsg(err instanceof Error ? err.message : 'Unable to start live terminal session');
      setStatus('error');
      if (!(err instanceof ApiError && err.status === 429)) return;
      const open = await api.listWebPtySessions().catch(() => ({ sessions: [] }));
      if (viewRef.current === view) setTaken(open.sessions);
    }
  }

  useEffect(() => {
    const container = hostRef.current;
    if (!container) return;

    const styles = getComputedStyle(document.documentElement);
    const bg = styles.getPropertyValue('--cc-term-bg').trim() || '#14171c';
    const fg = styles.getPropertyValue('--cc-term-text').trim() || '#e4e8ef';
    const cursor = styles.getPropertyValue('--cc-accent').trim() || '#7c93f5';

    const term = new XTerm({
      scrollback: 2000,
      fontSize: 13,
      fontFamily: '"JetBrains Mono", ui-monospace, SFMono-Regular, monospace',
      cursorBlink: true,
      convertEol: false,
      theme: {
        background: bg,
        foreground: fg,
        cursor,
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(container);
    try {
      fit.fit();
    } catch {
      // Ignore initial mount fit race
    }
    termRef.current = term;
    fitRef.current = fit;

    const dataDisp = term.onData((data) => {
      connRef.current?.sendInput(data);
    });
    const resizeDisp = term.onResize(({ cols, rows }) => {
      connRef.current?.resize(cols, rows);
    });
    const observer = new ResizeObserver(() => {
      if (container.clientWidth > 0 && container.clientHeight > 0) {
        try {
          fit.fit();
        } catch {
          // Ignore transient layout resize
        }
      }
    });
    observer.observe(container);

    void startSession();

    return () => {
      observer.disconnect();
      dataDisp.dispose();
      resizeDisp.dispose();
      detach();
      term.dispose();
      termRef.current = null;
      fitRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId]);

  function sendPreset(cmd: string): void {
    if (status !== 'live') return;
    connRef.current?.sendInput(`${cmd}\r`);
    termRef.current?.focus();
  }

  function handleCtrlC(): void {
    if (status !== 'live') return;
    connRef.current?.sendInput('\x03');
    termRef.current?.focus();
  }

  return (
    <div className="kp-web-pty" aria-label="Interactive Web Terminal">
      {question}
      <div className="kp-web-pty-head">
        <div className="kp-ag-row-left">
          <Terminal size={13} style={{ color: 'var(--cc-accent)' }} />
          <span className="cc-mono kp-web-pty-title" style={{ fontSize: 'var(--cc-fs-xs)', fontWeight: 500 }}>
            Terminal · {cwdLabel}
          </span>
          <span className={`kp-status-dot ${status === 'live' ? 'ok' : status === 'error' ? 'danger' : 'warn'}`} />
          <span className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)', color: 'var(--cc-text-3)' }}>
            {status === 'live' ? (mode === 'pty' ? 'live' : mode) : status}
          </span>
        </div>
        <div className="kp-ag-row-left" style={{ gap: 4 }}>
          {(['git status', 'ls -la', 'node -v'] as const).map((preset) => (
            <button
              key={preset}
              type="button"
              className="kp-ag-cli-chip cc-mono"
              disabled={status !== 'live'}
              onClick={() => sendPreset(preset)}
            >
              {preset}
            </button>
          ))}
          <button
            type="button"
            className="kp-ag-mini-btn"
            title="Send Ctrl+C"
            aria-label="Send Ctrl+C"
            disabled={status !== 'live'}
            onClick={handleCtrlC}
          >
            <Square size={13} />
          </button>
          <button
            type="button"
            className="kp-ag-mini-btn"
            title="Clear terminal"
            aria-label="Clear terminal"
            onClick={() => {
              termRef.current?.clear();
              termRef.current?.focus();
            }}
          >
            <Trash2 size={13} />
          </button>
          <button
            type="button"
            className="kp-ag-mini-btn"
            title="Restart terminal"
            aria-label="Restart terminal"
            onClick={() => void askWhenBusy('Restart', sessionRef.current, () => void endSession().then(() => startSession(true)))}
          >
            <RotateCw size={13} />
          </button>
          <button
            type="button"
            className="kp-ag-mini-btn"
            title="End terminal: stops the program in it"
            aria-label="End terminal"
            disabled={status !== 'live'}
            onClick={() =>
              void askWhenBusy('End', sessionRef.current, () =>
                void endSession().then(() => {
                  termRef.current?.writeln('\r\n\x1b[33m[terminal ended]\x1b[0m');
                  setStatus('closed');
                }),
              )
            }
          >
            <Power size={13} />
          </button>
          <button type="button" className="ag-icon-btn" title="Hide terminal: the program keeps running" aria-label="Hide terminal" onClick={onClose}>
            <X size={13} />
          </button>
        </div>
      </div>

      <div className="kp-web-pty-tabs" role="group" aria-label="Terminals of this project">
        {mine.map((item, index) => (
          <button key={item.id} type="button" className="kp-ag-cli-chip cc-mono" aria-pressed={item.id === shown} onClick={() => void show(item.id)}>
            {index + 1} {item.program ?? 'shell'}
          </button>
        ))}
        <button type="button" className="kp-ag-mini-btn" title="New terminal in this project" aria-label="New terminal" disabled={status === 'starting'} onClick={() => void show()}>
          <Plus size={12} />
        </button>
      </div>

      {errorMsg && (
        <div className="kp-ag-banner error" style={{ margin: '8px 12px' }}>
          <span>{errorMsg}</span>
        </div>
      )}
      {taken.length > 0 && (
        <ul className="kp-web-pty-taken" aria-label="Open terminals">
          {taken.map((item) => {
            const name = projectNames[item.projectId ?? ''] ?? item.cwdLabel;
            return (
              <li key={item.id}>
                <span className={`kp-status-dot ${item.running ? 'warn' : ''}`} />
                <span>{name}</span>
                <span className="cc-mono">
                  {item.running ? `${item.program ?? 'program'} running` : 'nothing running'} · opened {new Date(item.createdAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}
                </span>
                <button type="button" className="kp-ag-cli-chip" aria-label={`End the terminal of ${name}`} onClick={() => void askWhenBusy('End', item.id, () => void endOther(item.id))}>
                  End
                </button>
              </li>
            );
          })}
        </ul>
      )}

      <div ref={hostRef} className="kp-web-pty-xterm" />
    </div>
  );
}
