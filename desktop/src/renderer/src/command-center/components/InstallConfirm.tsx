// Read before anything is installed or removed: what it brings and what starts, or what is lost for good.
import { useCallback, useEffect, useRef, useState, type ReactElement } from 'react';
import type { InstallSummary, RemovalSummary, Users } from '../installSummary';
import { api } from '../apiClient';
import './installConfirm.css';

type Summary = InstallSummary | RemovalSummary;

interface Props {
  summary: Summary;
  onConfirm: () => void;
  onCancel: () => void;
}

export function InstallConfirm({ summary, onConfirm, onCancel }: Props): ReactElement {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const before = document.activeElement;
    if (!ref.current?.open) ref.current?.showModal();
    // Confirming takes the dialog off the page, and the browser gives the focus back only to one that is closed.
    return () => {
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }, []);

  const verb = 'lost' in summary ? summary.verb : 'Install';
  return (
    <dialog ref={ref} className="kp-install" aria-labelledby="kp-install-title" onClose={onCancel} onKeyDown={(event) => event.key === 'Escape' && event.stopPropagation()}>
      <h2 id="kp-install-title">
        {verb} {summary.name}?
      </h2>
      {'lost' in summary ? (
        <>
          <h3>What changes</h3>
          <Lines of={summary.lost} />
        </>
      ) : (
        <>
          <dl>
            <dt>Type</dt>
            <dd>{summary.kind}</dd>
            <dt>Publisher</dt>
            <dd>{summary.publisher}</dd>
            <dt>Source</dt>
            <dd>{summary.source}</dd>
          </dl>
          <h3>What it does</h3>
          <Lines of={summary.can} />
          {!summary.reviewed && <p className="kp-install-warning">Nobody at Kepler has reviewed this listing. Install it only if you trust the publisher.</p>}
        </>
      )}
      <footer>
        <button type="button" className="cc-btn" autoFocus onClick={() => ref.current?.close()}>
          Cancel
        </button>
        <button type="button" className={'lost' in summary ? 'cc-btn cc-btn-danger' : 'kp-gold-cta'} onClick={onConfirm}>
          {verb}
        </button>
      </footer>
    </dialog>
  );
}

function Lines({ of }: { of: string[] }): ReactElement {
  return (
    <ul>
      {of.map((line) => (
        <li key={line}>{line}</li>
      ))}
    </ul>
  );
}

/** One question at a time: `ask` shows it, and what was asked for runs only after the button that says so. */
export function useAsk(): { ask: (summary: Summary, run: () => void) => void; question: ReactElement | null } {
  const [asked, setAsked] = useState<{ summary: Summary; run: () => void } | null>(null);
  const ask = useCallback((summary: Summary, run: () => void) => setAsked({ summary, run }), []);
  const question = asked && (
    <InstallConfirm
      summary={asked.summary}
      onCancel={() => setAsked(null)}
      onConfirm={() => {
        setAsked(null);
        asked.run();
      }}
    />
  );
  return { ask, question };
}

/** The agents that have a server or a plugin, read now: the list on the page may be old. */
export async function usersOf(kind: 'assigned_mcp_server_ids' | 'assigned_plugin_ids', id: string): Promise<Users> {
  try {
    return (await api.getOrganisationAgents()).agents.filter((agent) => agent[kind]?.includes(id)).map((agent) => agent.name);
  } catch {
    return null;
  }
}
