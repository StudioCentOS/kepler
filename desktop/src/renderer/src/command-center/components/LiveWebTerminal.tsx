import { useEffect, useRef, useState, type ReactElement } from 'react';
import { FitAddon } from '@xterm/addon-fit';
import { Terminal as XTerm } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { Power, RotateCw, Square, Terminal, Trash2, X } from 'lucide-react';
import { api, ApiError, connectWebPty } from '../apiClient';
import { forgetTerminal, projectTerminal, rememberTerminal } from '../projectTerminals';

export interface LiveWebTerminalProps {
  projectId?: string;
  onClose: () => void;
}

export function LiveWebTerminal({ projectId, onClose }: LiveWebTerminalProps): ReactElement {
  const [cwdLabel, setCwdLabel] = useState('workspace');
  const [mode, setMode] = useState('connecting');
  const [status, setStatus] = useState<'starting' | 'live' | 'closed' | 'error'>('starting');
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const hostRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<XTerm | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const connRef = useRef<{ sendInput: (d: string) => void; resize: (c: number, r: number) => void; close: () => void } | null>(null);
  const sessionRef = useRef<string | null>(null);
  /** Grows every time the view changes terminal, so a late answer is recognised. */
  const viewRef = useRef(0);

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

  /** The terminal this project already has, when it is still alive on the server. */
  async function openTerminal(cols: number, rows: number): Promise<{ id: string; label?: string; mode?: string }> {
    const kept = projectTerminal(projectId);
    if (kept) {
      const alive = await api.resizeWebPtySession(kept, cols, rows).then(() => true, (error: unknown) => {
        if (error instanceof ApiError && error.status === 404) return false;
        throw error;
      });
      if (alive) return { id: kept };
      forgetTerminal(projectId, kept);
    }
    const { session } = await api.createWebPtySession({ projectId, cols, rows });
    rememberTerminal(projectId, session.id);
    return { id: session.id, label: session.cwdLabel, mode: session.mode };
  }

  async function startSession(): Promise<void> {
    detach();
    const view = viewRef.current;
    setStatus('starting');
    setErrorMsg(null);
    const term = termRef.current;
    if (term) {
      term.reset();
      term.writeln('\x1b[90mConnecting to the terminal…\x1b[0m');
    }

    try {
      const cols = term?.cols ?? 100;
      const rows = term?.rows ?? 22;
      const { id: sid, label, mode: kind } = await openTerminal(cols, rows);
      // Another project was chosen meanwhile: its own view is up, this terminal waits.
      if (viewRef.current !== view) return;
      sessionRef.current = sid;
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
      fontSize: 12.5,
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
      <div className="kp-web-pty-head">
        <div className="kp-ag-row-left">
          <Terminal size={13} style={{ color: 'var(--cc-accent)' }} />
          <span className="cc-mono" style={{ fontSize: 12, fontWeight: 500 }}>
            Terminal · {cwdLabel}
          </span>
          <span className={`kp-status-dot ${status === 'live' ? 'ok' : status === 'error' ? 'danger' : 'warn'}`} />
          <span className="cc-mono" style={{ fontSize: 10.5, color: 'var(--cc-text-3)' }}>
            {status === 'live' ? mode : status}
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
            disabled={status !== 'live'}
            onClick={handleCtrlC}
          >
            <Square size={10} />
          </button>
          <button
            type="button"
            className="kp-ag-mini-btn"
            title="Clear terminal"
            onClick={() => {
              termRef.current?.clear();
              termRef.current?.focus();
            }}
          >
            <Trash2 size={10} />
          </button>
          <button
            type="button"
            className="kp-ag-mini-btn"
            title="Restart terminal"
            onClick={() => void endSession().then(startSession)}
          >
            <RotateCw size={10} />
          </button>
          <button
            type="button"
            className="kp-ag-mini-btn"
            title="End terminal: stops the program in it"
            aria-label="End terminal"
            disabled={status !== 'live'}
            onClick={() =>
              void endSession().then(() => {
                termRef.current?.writeln('\r\n\x1b[33m[terminal ended]\x1b[0m');
                setStatus('closed');
              })
            }
          >
            <Power size={10} />
          </button>
          <button type="button" className="ag-icon-btn" title="Hide terminal: the program keeps running" aria-label="Hide terminal" onClick={onClose}>
            <X size={13} />
          </button>
        </div>
      </div>

      {errorMsg && (
        <div className="kp-ag-banner error" style={{ margin: '6px 10px' }}>
          <span>{errorMsg}</span>
        </div>
      )}

      <div ref={hostRef} className="kp-web-pty-xterm" />
    </div>
  );
}
